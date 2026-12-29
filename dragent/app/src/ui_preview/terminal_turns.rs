//! An agent's work among a terminal's commands: working, done with its steps
//! folded or open, and being written back to.
use super::*;
use crate::agent::controller::block::{AgentBlock, AgentBlockKind as Kind, ToolStepStatus};
use crate::chat::in_terminal::{latest_turn, render, Turns};
use warpui::elements::{CrossAxisAlignment, Flex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    Working,
    Done,
    /// Its steps opened.
    Open,
}

impl Preview {
    pub(super) fn terminal_turns_preview(&self, look: Look, dark: bool) -> Box<dyn Element> {
        let theme = if dark { Theme::default() } else { Theme::light() };
        let now = chrono::Utc::now().timestamp_millis();
        let make = |id, kind| {
            let mut block = AgentBlock::new(id, uuid::Uuid::nil(), kind);
            block.created_at_unix_ms = now - 40_000 + id as i64 * 1_000;
            block
        };
        let tool = |id, name: &str, args: &str, output: Option<&str>| {
            make(
                id,
                Kind::ToolStep {
                    tool_id: format!("turn-{id}"),
                    name: name.into(),
                    icon: String::new(),
                    args_summary: args.into(),
                    status: if output.is_some() { ToolStepStatus::Done } else { ToolStepStatus::Running },
                    result_summary: output.map(Into::into),
                    duration_ms: output.map(|_| 340),
                    expanded: false,
                    diff: None,
                },
            )
        };
        let say = |id, text: &str| make(id, Kind::AgentMessage { text: text.into(), is_streaming: false });
        let mut children = vec![
            say(3, "The test imports a helper that was renamed. I’ll look at both."),
            tool(4, "Read File", "src/checkout/payment.ts", Some("Read 148 lines")),
            tool(5, "Search Files", "redirectAfterPayment", Some("src/checkout/payment.ts:42")),
        ];
        let working = look == Look::Working;
        let mut answer = None;
        if working {
            children.push(tool(6, "Run Command", "npm test", None));
        } else {
            children.push(tool(6, "Run Command", "npm test", Some("Tests: 12 passed, 12 total")));
            answer = Some(say(7, "Fixed. The test still called `redirectAfterPayment`, which is `finishPayment` now.\n\nI changed the import in `payment.test.ts` and ran the tests again: all 12 pass."));
        }
        let mut blocks = vec![
            make(1, Kind::UserQuery { text: "Fix `npm test`".into(), author: None, attached_blocks: Vec::new(), attachments: Vec::new(), checkpoint: None }),
            make(2, Kind::TurnGroup {
                expanded: true,
                started_at_ms: now - 38_000,
                duration_ms: (!working).then_some(36_000),
                status_note: None,
                agent: Some("claude".into()),
                children,
            }),
        ];
        // A turn that ended has its answer beside it.
        blocks.extend(answer);
        let shimmers = RefCell::new(HashMap::new());
        let diagrams = RefCell::new(HashMap::new());
        let open: HashSet<String> = if look == Look::Open {
            ["clock:1", "clock:b2", "clock:b3"].map(String::from).into()
        } else {
            HashSet::new()
        };
        let turns = Turns {
            ctx: crate::terminal::render::BlockRenderContext {
                entry_hint: None,
                link_hint: None,
                hovered_link: None,
                dir_hover: Default::default(),
                mouse_states: &self.hovers,
                shimmer_states: &shimmers,
                diagram_states: &diagrams,
                content_width_px: 820.0,
                theme,
                mono: self.code,
                dir_sort: Default::default(),
                dir_view: Default::default(),
                feedback_editor: None,
                question_editor: None,
                block_filter_editor: None,
                block_filter_match_index: 0,
                block_divider_enabled: true,
                copied_key: None,
                fixing: None,
            },
            blocks: &blocks,
            open: &open,
            latest: latest_turn(&blocks),
            busy: working,
            may_act: true,
        };
        let printed = |text: &str, color| {
            Text::new(text.to_string(), self.code, crate::theme::text_size(13.0)).with_color(color).finish()
        };
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(crate::terminal::render::agent_transcript::MESSAGE_GAP)
            .with_child(printed("$ npm test", theme.main_text()))
            .with_child(printed("FAIL  src/checkout/payment.test.ts\n  TypeError: redirectAfterPayment is not a function\n\nTests: 1 failed, 11 passed, 12 total", theme.sub_text()));
        for block in &blocks {
            let own = |_: &AgentBlock| warpui::elements::Empty::new().finish();
            if let Some(drawn) = render(block, &turns, theme, self.code, &HashSet::new(), &own) {
                column = column.with_child(drawn);
            }
        }
        let edge = crate::theme::TERMINAL_PADDING_LEFT;
        Container::new(column.finish())
            .with_horizontal_padding(edge)
            .with_vertical_padding(24.0)
            .with_background_color(theme.content_background())
            .finish()
    }
}
