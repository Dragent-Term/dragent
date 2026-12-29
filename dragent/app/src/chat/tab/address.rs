//! A chat tab in the saved layout: one line of text, kept where a browser
//! tab keeps its web address.

use uuid::Uuid;

/// The agent of a tab that shows a chat someone else shared. Its link holds
/// the key, so it isn't saved: after a restart the tab asks for it again.
pub const SHARED_AGENT: &str = "shared";

const PREFIX: &str = "dragent-chat:";

/// A row of the conversation, and how far down the view its top was.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub row: String,
    pub top: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    /// `None`: nothing was said in it yet.
    pub chat: Option<Uuid>,
    pub agent: String,
    /// Where the person was reading; `None` follows the end.
    pub reading: Option<Reading>,
    /// The newest entry the person saw.
    pub seen: u64,
}

impl Address {
    pub fn parse(text: &str) -> Option<Self> {
        let rest = text.strip_prefix(PREFIX)?;
        let (chat, query) = rest.split_once('?').unwrap_or((rest, ""));
        let mut address = Address {
            chat: Uuid::parse_str(chat).ok(),
            agent: dragent_acp::agents::AGENTS[0].id.to_string(),
            reading: None,
            seen: 0,
        };
        let mut top = 0.0;
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                "agent" if dragent_acp::is_chat_agent(&value) || value == SHARED_AGENT => {
                    address.agent = value.into_owned()
                }
                "at" => {
                    address.reading = Some(Reading {
                        row: value.into_owned(),
                        top: 0.0,
                    })
                }
                "top" => {
                    top = value
                        .parse()
                        .ok()
                        .filter(|top: &f32| top.is_finite())
                        .unwrap_or(0.0)
                }
                "seen" => address.seen = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        if let Some(reading) = &mut address.reading {
            reading.top = top;
        }
        Some(address)
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let chat = self
            .chat
            .map_or_else(|| "new".to_string(), |chat| chat.to_string());
        write!(f, "{PREFIX}{chat}?agent={}&seen={}", self.agent, self.seen)?;
        if let Some(Reading { row, top }) = &self.reading {
            let row: String = url::form_urlencoded::byte_serialize(row.as_bytes()).collect();
            write!(f, "&at={row}&top={}", top.round())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_tab_comes_back_as_it_was() {
        for address in [
            Address {
                chat: Some(Uuid::from_u128(7)),
                agent: "codex".into(),
                reading: Some(Reading {
                    row: "reply:a&b=1#3".into(),
                    top: -240.0,
                }),
                seen: 812,
            },
            Address {
                chat: None,
                agent: "claude".into(),
                reading: None,
                seen: 0,
            },
        ] {
            assert_eq!(Address::parse(&address.to_string()), Some(address));
        }
    }

    #[test]
    fn web_addresses_are_not_chats() {
        assert_eq!(Address::parse("https://example.com/?agent=codex"), None);
        assert_eq!(Address::parse("about:blank"), None);
        // Something a newer version wrote still opens.
        let odd = Address::parse("dragent-chat:new?agent=later&top=NaN&at=you%3A1&more=1").unwrap();
        assert_eq!(
            (odd.agent.as_str(), odd.reading.unwrap().top),
            ("claude", 0.0)
        );
    }
}
