//! Chips that outlive the field: text with its chips read out, put back, and
//! carried by copy and paste. Only for fields that have an agent chat's `@`
//! menu; every other field copies and pastes plain text.

use std::path::PathBuf;
use std::sync::Mutex;

use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::model::*;
use super::InputEditor;
use crate::console::mention_popup::MentionKind;

/// A chip apart from the field it was in, `start` counted in characters of
/// the text it goes with.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KeptChip {
    pub start: usize,
    pub label: String,
    pub path: PathBuf,
    #[serde(default)]
    pub is_dir: bool,
    #[serde(default)]
    pub kind: MentionKind,
}

/// What was copied last out of a chat's message box: the words other apps
/// get, and the text with its chips.
static COPIED: Mutex<Option<(String, String, Vec<KeptChip>)>> = Mutex::new(None);

/// `chips` that lie wholly in `start..end`, counted from `start`.
fn within(chips: &[ChipSpan], start: usize, end: usize) -> Vec<KeptChip> {
    chips
        .iter()
        .filter(|chip| chip.range.start >= start && chip.range.end <= end)
        .map(|chip| KeptChip {
            start: chip.range.start - start,
            label: chip.label.clone(),
            path: chip.path.clone(),
            is_dir: chip.is_dir,
            kind: chip.kind,
        })
        .collect()
}

/// The chips of `text` that are really where they say they are.
fn spans(text: &str, at: usize, chips: Vec<KeptChip>) -> Vec<ChipSpan> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans: Vec<ChipSpan> = chips
        .into_iter()
        .filter_map(|chip| {
            let end = chip.start.checked_add(chip.label.chars().count())?;
            let there: String = chars.get(chip.start..end)?.iter().collect();
            (end > chip.start && there == chip.label).then(|| ChipSpan {
                range: at + chip.start..at + end,
                path: chip.path,
                label: chip.label,
                is_dir: chip.is_dir,
                kind: chip.kind,
            })
        })
        .collect();
    spans.sort_by_key(|span| span.range.start);
    let mut until = 0;
    spans.retain(|span| {
        let apart = span.range.start >= until;
        if apart {
            until = span.range.end;
        }
        apart
    });
    spans
}

impl InputEditor {
    /// The text's chips, to put back with [`Self::set_text_with_chips`].
    pub fn kept_chips(&self) -> Vec<KeptChip> {
        within(&self.chip_spans, 0, self.buffer.len_chars())
    }

    pub fn set_text_with_chips(
        &mut self,
        text: &str,
        chips: Vec<KeptChip>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.set_text(text, ctx);
        self.chip_spans = spans(text, 0, chips);
    }

    /// Put `text` in at the caret, its chips with it, as one step to undo.
    pub fn insert_with_chips(
        &mut self,
        text: &str,
        chips: Vec<KeptChip>,
        ctx: &mut ViewContext<Self>,
    ) {
        let text = text.replace('\r', "");
        self.insert_text_at_cursor(&text, ctx);
        let start = self.cursor.saturating_sub(text.chars().count());
        self.chip_spans.extend(spans(&text, start, chips));
        self.chip_spans.sort_by_key(|chip| chip.range.start);
        ctx.notify();
    }

    /// Copy the selection with its chips. False when there are none in it:
    /// then it is copied as plain text.
    pub(crate) fn copy_with_chips(&self, ctx: &mut ViewContext<Self>) -> bool {
        if !self.mention_sources {
            return false;
        }
        let Some((start, end)) = self.active_selection_range() else {
            return false;
        };
        let (start, end) = self.expand_range_to_chips(start, end);
        let chips = within(&self.chip_spans, start, end);
        if chips.is_empty() {
            return false;
        }
        let shown = self.buffer.slice(start..end).to_string();
        let named = named(&shown, &spans(&shown, 0, chips.clone()));
        if let Ok(mut copied) = COPIED.lock() {
            *copied = Some((named.clone(), shown, chips));
        }
        ctx.clipboard().write(ClipboardContent::plain_text(named));
        true
    }

    /// Paste what [`Self::copy_with_chips`] copied, if that is still what the
    /// clipboard holds.
    pub(crate) fn paste_with_chips(&mut self, words: &str, ctx: &mut ViewContext<Self>) -> bool {
        if !self.mention_sources {
            return false;
        }
        let copied = COPIED.lock().ok().and_then(|copied| copied.clone());
        let Some((_, shown, chips)) = copied.filter(|(named, ..)| named == words) else {
            return false;
        };
        self.insert_with_chips(&shown, chips, ctx);
        true
    }
}

/// `text` as it is sent: each chip spelled out so any agent knows what it
/// names, everything else as typed.
pub(super) fn named(text: &str, chips: &[ChipSpan]) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    for chip in chips {
        let (start, end) = (
            chip.range.start.min(chars.len()),
            chip.range.end.min(chars.len()),
        );
        if start < at {
            continue;
        }
        out.extend(&chars[at..start]);
        match chip.kind {
            MentionKind::Skill => out.push_str(&format!("the \"{}\" skill", chip.label)),
            MentionKind::Mcp => out.push_str(&format!("the \"{}\" MCP server", chip.label)),
            MentionKind::Chat => {
                out.push_str(&format!("[{}]({})", chip.label, chip.path.display()))
            }
            MentionKind::Said => out.push_str(&chip.path.to_string_lossy()),
            _ => out.extend(&chars[start..end]),
        }
        at = end;
    }
    out.extend(&chars[at.min(chars.len())..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip(start: usize, label: &str, path: &str, kind: MentionKind) -> KeptChip {
        KeptChip {
            start,
            label: label.into(),
            path: path.into(),
            is_dir: false,
            kind,
        }
    }

    #[test]
    fn chips_are_only_put_back_where_their_name_stands() {
        let text = "ask é Login now";
        let good = chip(6, "Login", "dragent://chat/1", MentionKind::Chat);
        let kept = spans(
            text,
            10,
            vec![
                chip(4, "Login", "x", MentionKind::Chat),
                good.clone(),
                chip(99, "Login", "x", MentionKind::Chat),
                chip(6, "Login", "twice", MentionKind::Chat),
                chip(usize::MAX, "Login", "x", MentionKind::Chat),
            ],
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].range, 16..21);
        assert_eq!(kept[0].path, good.path);
    }

    #[test]
    fn a_chip_is_spelled_out_for_the_agent() {
        let text = "ask Login with $tidy";
        let chips = vec![
            chip(4, "Login", "dragent://chat/1", MentionKind::Chat),
            chip(15, "$tidy", "the \"tidy\" skill", MentionKind::Said),
        ];
        assert_eq!(
            named(text, &spans(text, 0, chips)),
            "ask [Login](dragent://chat/1) with the \"tidy\" skill"
        );
    }
}
