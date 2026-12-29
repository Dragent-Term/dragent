//! What keys mean in the message box, and the earlier messages Up and Down
//! step through. No views here, so every case can be tested.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Chord {
    pub shift: bool,
    pub alt: bool,
    pub cmd: bool,
    pub ctrl: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    pub working: bool,
    pub can_steer: bool,
    /// The person's setting: Enter steers and Cmd/Ctrl+Enter waits.
    pub steer_on_enter: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enter {
    NewLine,
    Send { steer: bool },
    Ignore,
}

/// Cmd on a Mac, Ctrl elsewhere.
pub fn primary(chord: Chord, mac: bool) -> bool {
    if mac {
        chord.cmd
    } else {
        chord.ctrl
    }
}

pub fn enter(chord: Chord, mac: bool, turn: Turn) -> Enter {
    if chord.shift || chord.alt {
        return Enter::NewLine;
    }
    let other = if mac { chord.ctrl } else { chord.cmd };
    if other {
        return Enter::Ignore;
    }
    let steer = turn.working && turn.can_steer && (primary(chord, mac) != turn.steer_on_enter);
    Enter::Send { steer }
}

/// The chord that does the other thing from plain Enter, as shown beside a button.
pub fn other_enter_label(mac: bool) -> &'static str {
    if mac {
        "⌘↵"
    } else {
        "Ctrl ↵"
    }
}

/// Messages already sent, oldest first, and where Up and Down have got to.
#[derive(Debug, Default)]
pub struct History {
    sent: Vec<String>,
    /// What the tab last passed in, so an unchanged list keeps local sends.
    seen: Vec<String>,
    at: Option<usize>,
}

impl History {
    pub fn follow(&mut self, sent: &[String]) {
        if self.seen != sent {
            self.seen = sent.to_vec();
            self.sent = sent.to_vec();
            self.at = None;
        }
    }

    pub fn push(&mut self, text: &str) {
        self.at = None;
        if !text.trim().is_empty() && self.sent.last().is_none_or(|last| last != text) {
            self.sent.push(text.to_string());
        }
    }

    /// Whether the box still shows a recalled message as it was.
    fn recalling(&self, current: &str) -> bool {
        self.at
            .and_then(|at| self.sent.get(at))
            .is_some_and(|sent| sent == current)
    }

    /// What Up shows. `None` leaves the box alone.
    pub fn earlier(&mut self, current: &str) -> Option<String> {
        let at = if self.recalling(current) {
            self.at?.checked_sub(1)?
        } else if current.is_empty() {
            self.sent.len().checked_sub(1)?
        } else {
            return None;
        };
        self.at = Some(at);
        self.sent.get(at).cloned()
    }

    /// What Down shows; past the newest the box empties.
    pub fn later(&mut self, current: &str) -> Option<String> {
        if !self.recalling(current) {
            return None;
        }
        let next = self.at? + 1;
        self.at = (next < self.sent.len()).then_some(next);
        Some(
            self.at
                .and_then(|at| self.sent.get(at))
                .cloned()
                .unwrap_or_default(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_in_every_combination() {
        for mac in [true, false] {
            let held = Chord {
                cmd: mac,
                ctrl: !mac,
                ..Chord::default()
            };
            for working in [false, true] {
                for can_steer in [false, true] {
                    for steer_on_enter in [false, true] {
                        let turn = Turn {
                            working,
                            can_steer,
                            steer_on_enter,
                        };
                        let live = working && can_steer;
                        assert_eq!(
                            enter(Chord::default(), mac, turn),
                            Enter::Send {
                                steer: live && steer_on_enter
                            },
                            "plain Enter, mac {mac}, {turn:?}"
                        );
                        assert_eq!(
                            enter(held, mac, turn),
                            Enter::Send {
                                steer: live && !steer_on_enter
                            },
                            "Cmd/Ctrl+Enter, mac {mac}, {turn:?}"
                        );
                        for newline in [
                            Chord {
                                shift: true,
                                ..Chord::default()
                            },
                            Chord {
                                alt: true,
                                ..Chord::default()
                            },
                        ] {
                            assert_eq!(enter(newline, mac, turn), Enter::NewLine);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_other_platforms_chord_does_nothing() {
        let ctrl = Chord {
            ctrl: true,
            ..Chord::default()
        };
        assert_eq!(enter(ctrl, true, Turn::default()), Enter::Ignore);
        let cmd = Chord {
            cmd: true,
            ..Chord::default()
        };
        assert_eq!(enter(cmd, false, Turn::default()), Enter::Ignore);
    }

    fn history(sent: &[&str]) -> History {
        let mut history = History::default();
        history.follow(&sent.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        history
    }

    #[test]
    fn up_and_down_step_through_sent_messages() {
        let mut history = history(&["one", "two"]);
        assert_eq!(history.earlier("").as_deref(), Some("two"));
        assert_eq!(history.earlier("two").as_deref(), Some("one"));
        assert_eq!(history.earlier("one"), None);
        assert_eq!(history.later("one").as_deref(), Some("two"));
        assert_eq!(history.later("two").as_deref(), Some(""));
        assert_eq!(history.later(""), None);
    }

    #[test]
    fn typed_text_is_never_replaced() {
        let mut history = history(&["one", "two"]);
        assert_eq!(history.earlier("half typed"), None);
        assert_eq!(history.earlier("").as_deref(), Some("two"));
        assert_eq!(history.earlier("two, edited"), None);
        assert_eq!(history.later("two, edited"), None);
    }

    #[test]
    fn a_sent_message_is_kept_until_the_tab_says_otherwise() {
        let mut history = history(&["one"]);
        history.push("two");
        history.follow(&["one".to_string()]);
        assert_eq!(history.earlier("").as_deref(), Some("two"));
        history.follow(&["one".to_string(), "three".to_string()]);
        assert_eq!(history.earlier("").as_deref(), Some("three"));
    }
}
