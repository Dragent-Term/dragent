//! What the agent suggests in a terminal: every state of its card, between
//! a failed command and the command line.
use super::*;
use crate::chat::media::TileState;
use crate::terminal::view::agent_back::{Back, How};
use crate::terminal::view::agent_show::{step_key, AgentShow, Chosen, Log};
use dragent_host::chat::UndoFile;
use crate::chat::composer::{ChatComposer, Compact, ComposerFonts, ComposerState};
use crate::terminal::suggestion::card::{ask_button, Card};
use crate::terminal::suggestion::change::Change;
use crate::terminal::suggestion::offer::{Offer, What};
use crate::terminal::suggestion::story::Added;
use crate::terminal::suggestion::work::{Asked, Background, Doing, Edited, Pick, Said, Step, Undo, Want, Wanted, Went, Work};
use crate::terminal::suggestion::{Answer, Stage, Suggestion};
use warpui::elements::{Border, CrossAxisAlignment, Expanded, Flex, MainAxisAlignment, MainAxisSize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    /// Its agent needs Dragent's account.
    Account,
    /// Only the failed command and its button.
    Failed,
    Looking,
    Command,
    Risky,
    Change,
    /// All of a long one.
    Whole,
    Written,
    Words,
    Trouble,
    Asking,
    /// Its box with a picture, a file, a quote and a command.
    With,
    /// A message waits for the work to end.
    Waits,
    /// Its commands, as typing `/` shows them.
    Slash,
    /// Nobody is ready to be asked.
    Nobody,
    Thinking,
    Small,
    /// The agent at work: now, and with its steps open.
    Working,
    Steps,
    WantsRun,
    WantsRisky,
    WantsChange,
    Question,
    Fixed,
    StillFails,
    Background,
    Stopped,
    Undone,
    /// It leads a team, which is at work; and once that is done.
    Team,
    TeamDone,
    /// It made a workspace.
    Made,
    /// A long answer, and one that is being written.
    Long,
    Writes,
    /// Pictures and files the person sent, and pictures the agent took.
    Pictures,
    /// One of its steps shows what it did.
    Opened,
    /// Asked whether to go back to before it, of an agent that can and of
    /// one that starts fresh; and once it was taken back.
    GoingBack,
    StartsFresh,
    WhileItWorks,
    TakenBack,
}

/// The states of an agent that works by itself.
const WORKS: [State; 23] = [
    State::Waits,
    State::Working,
    State::Steps,
    State::WantsRun,
    State::WantsRisky,
    State::WantsChange,
    State::Question,
    State::Fixed,
    State::StillFails,
    State::Background,
    State::Stopped,
    State::Undone,
    State::Team,
    State::TeamDone,
    State::Made,
    State::Long,
    State::Writes,
    State::Pictures,
    State::Opened,
    State::GoingBack,
    State::StartsFresh,
    State::WhileItWorks,
    State::TakenBack,
];

/// A picture file of `width` by `height`, made once.
fn picture(name: &str, width: u32, height: u32, hue: u8) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join("dragent-preview-pictures");
    let path = folder.join(name);
    if !path.exists() {
        let png = super::chat_media::sample_png(width, height, hue);
        let _ = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, png));
    }
    path
}

/// What the first step did, as its chat has it.
fn tests_ran() -> crate::chat::from_events::Conversation {
    use dragent_host::chat::{ChatEvent, Entry};
    let tool = serde_json::from_value(serde_json::json!({
        "id": "npm test", "title": "npm test", "kind": "execute", "status": "failed", "name": "Bash",
        "input": { "command": "npm test" },
    }));
    let output = "FAIL  src/checkout/payment.test.ts\n  TypeError: redirectAfterPayment is not a function\n\nTests: 1 failed, 11 passed";
    let events = [
        ChatEvent::Tool(tool.expect("a step")),
        ChatEvent::ToolUpdate {
            id: "npm test".into(),
            title: None,
            status: None,
            output: Some(output.into()),
            exit_code: Some(1),
            changes: Vec::new(),
            images: Vec::new(),
        },
    ];
    let entries = events.into_iter().zip(1..).map(|(event, seq)| Entry { seq, turn: 1, at_ms: 0, event });
    let entries: Vec<_> = entries.collect();
    crate::chat::from_events::Conversation::from_entries("claude", &entries)
}

/// What the block of `state` shows beside words.
fn show(state: State) -> AgentShow {
    let mut show = AgentShow::default();
    let back = |how| Some(Back { turn: 1, how });
    let file = |path: &str, changed_since| UndoFile { path: path.into(), changed_since };
    match state {
        State::Pictures => {
            show.book.looked_for("/demo/notes/old-plan.pdf".into(), false);
            for (name, size) in [("sketch.png", (640, 480)), ("page.png", (1200, 760)), ("before.png", (900, 560)), ("after.png", (900, 560))] {
                show.book.loaded(picture(name, size.0, size.1, 0), TileState::Ready { size }, None);
            }
        }
        State::Opened => {
            show.open.borrow_mut().insert(step_key(1, "npm test"));
            show.logs.insert(1, Log::Here(Box::new(tests_ran())));
            show.open.borrow_mut().insert(step_key(1, "src/checkout/payment.ts"));
            let (from, to) = (warpui::geometry::vector::vec2f(60.0, 60.0), warpui::geometry::vector::vec2f(330.0, 64.0));
            show.chosen = Some(Chosen { turn: 1, words: "run the test again".into(), from, to });
        }
        State::GoingBack => {
            let files = [file("src/checkout/payment.ts", false), file("src/checkout/cart.ts", false), file("README.md", true)];
            show.back = back(How::Ask(files.into()));
        }
        State::StartsFresh => show.back = back(How::Ask(Vec::new())),
        State::WhileItWorks => {
            show.back = back(How::No { why: "The agent is still working. Stop it first, then go back.".into(), afresh: false });
        }
        _ => {}
    }
    show
}

/// What the agent did, and wants, in `state`.
fn work(state: State) -> Work {
    let mut work = Work { busy: true, ..Work::default() };
    let mut step = |doing, about: &str, went| {
        work.steps.push(Step { id: about.into(), doing, about: about.into(), went });
    };
    step(Doing::Run, "npm test", Went::Badly);
    step(Doing::Search, "redirectAfterPayment", Went::Well);
    step(Doing::Read, "src/checkout/payment.ts", Went::Well);
    let mut payment = Edited { name: "src/checkout/payment.ts".into(), lines: Vec::new() };
    payment.add("@@ -1,8 +1,9 @@\n import { Cart } from '../cart';\n+import { finishPayment } from './finish';\n import { track } from '../analytics';\n \n export async function pay(cart: Cart) {\n   const order = await submit(cart);\n   track('paid', order.id);\n-  return redirectAfterPayment(order);\n+  return finishPayment(order);\n }\n");
    let want = |what| Want { id: "q".into(), what, allow: Some("yes".into()), refuse: Some("no".into()) };
    match state {
        State::WantsRun => {
            work.wants = vec![want(Wanted::Run { command: "npm install vitest@3".into(), always: Some("npm install".into()) })];
        }
        State::WantsRisky => work.wants = vec![want(Wanted::Run { command: "rm -rf node_modules && npm ci".into(), always: None })],
        State::WantsChange => work.wants = vec![want(Wanted::Change(vec![payment]))],
        State::Question => {
            let pick = |label: &str, about: &str| Pick { value: label.into(), label: label.into(), about: about.into(), on: false };
            let asked = Asked {
                field: "way".into(),
                question: "The helper is gone. Which one takes its place?".into(),
                options: vec![
                    pick("finishPayment", "New last week, also sends the receipt"),
                    pick("redirectTo", "Only opens the thank-you page"),
                ],
                many: false,
                other: true,
                given: None,
            };
            work.wants = vec![Want { allow: None, refuse: None, ..want(Wanted::Know(vec![asked])) }];
        }
        _ => {
            step(Doing::Change, "src/checkout/payment.ts", Went::Well);
            work.edited = vec![payment];
            let went = match state {
                State::Working | State::Steps | State::Waits => Went::Now,
                State::StillFails => Went::Badly,
                _ => Went::Well,
            };
            let mut step = |doing, about: &str, went| {
                work.steps.push(Step { id: format!("{about}2"), doing, about: about.into(), went });
            };
            step(Doing::Run, "npm test", went);
        }
    }
    if !matches!(state, State::Team | State::TeamDone | State::Made | State::Long | State::Writes) {
        let said = |after, text: &str| Said { after, text: text.into() };
        work.said = vec![said(0, "I’ll run the test again to see what it calls."), said(3, "The helper is called `finishPayment` now. I’ll use that and test again.")];
    }
    if matches!(state, State::Long | State::Writes) {
        work.edited.clear();
        work.steps.truncate(3);
        let end = if state == State::Long { LONG.len() } else { LONG.find("- **Wallet").unwrap() + 40 };
        work.said = vec![Said { after: 0, text: "I’ll read the project’s files first.".into() }, Said { after: 3, text: LONG[..end].into() }];
    }
    if matches!(state, State::Pictures | State::Opened | State::GoingBack | State::StartsFresh | State::WhileItWorks | State::TakenBack) {
        work.at = Some((uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2)));
    }
    if state == State::Pictures {
        let id = work.steps[1].id.clone();
        work.took(&id, &[picture("page.png", 1200, 760, 40)]);
        let (before, after) = (picture("before.png", 900, 560, 0), picture("after.png", 900, 560, 90));
        let words = format!("The button is red now, in light and dark.\n\n![Before]({}) ![After]({})", before.display(), after.display());
        work.said.push(Said { after: work.steps.len(), text: words });
    }
    if state == State::Made {
        work.made = vec![crate::terminal::suggestion::crew::Made { name: "Login page".into(), path: "/demo/login-page".into(), agent: Some("codex".into()) }];
    }
    if matches!(state, State::Team | State::Made) {
        work.edited.clear();
    }
    if state == State::Background {
        work.jobs = vec![Background { id: "1".into(), title: "npm run dev".into() }];
    }
    work.undo = match state {
        State::Undone => Undo::Done,
        State::Fixed | State::StillFails | State::Background | State::Stopped => Undo::Can,
        _ => Undo::No,
    };
    work
}

/// Its team in `state`: one worker waits for the person.
fn crews(state: State) -> Vec<crate::chat::workers::Crew> {
    use crate::chat::workers::{Ask, Crew, Over, Standing, Worker};
    let done = state == State::TeamDone;
    if !done && state != State::Team {
        return Vec::new();
    }
    let worker = |task: &str, agent: &str, title: &str, doing: &str, standing| Worker {
        team: "t".into(),
        task: task.into(),
        session: task.into(),
        folder: None,
        agent: agent.into(),
        title: title.into(),
        doing: if done { "Finished, all checks pass".into() } else { doing.into() },
        asks: (standing == Standing::NeedsYou).then(|| "npm install stripe".into()),
        standing: if done { Standing::Done } else { standing },
        started_ms: 0,
        ended_ms: (done || standing == Standing::Done).then_some(1),
    };
    let ask = Ask {
        id: 1,
        text: "Which payment page comes first?".into(),
        choices: vec!["Cards".into(), "Bank transfer".into()],
        at_ms: 1,
        open: !done,
    };
    vec![Crew {
        team: "t".into(),
        running: !done,
        done: if done { 3 } else { 1 },
        total: 3,
        messages: 0,
        workers: vec![
            worker("1", "claude", "Payment service", "Finished, all checks pass", Standing::Done),
            worker("2", "codex", "Payment page", "waiting for your approval", Standing::NeedsYou),
            worker("3", "opencode", "Receipts by email", "working", Standing::Working),
        ],
        asks: vec![ask],
        over: done.then(|| Over { team: "t".into(), said: "All 3 tasks finished.".into(), at_ms: 2 }),
    }]
}

const LONG: &str = "This is the backend of **Acme**, a platform for social giveaways, games and payments.\n\n### What it does\n\n- **Giveaways**: create, pay for, join and leave them, then claim the reward\n- **Games**: trivia, word guess and number puzzles\n- **Wallet**: balances, transactions and withdrawals\n\n### How it’s built\n\nTypeScript with NestJS, and PostgreSQL through TypeORM. It is deployed as four functions:\n\n| Function | What it does |\n| --- | --- |\n| Main API | Answers all requests under `/api/v1` |\n| Scheduler | Starts and ends giveaways |\n\nTo run it on your computer:\n\n```sh\nnpm install\nnpm run start:dev\n```\n\n> `src/database/data-source.ts` changes the tables to match the code when the app starts, so use a database of your own.\n";

const BEFORE: &str = "import { Cart } from '../cart';\nimport { track } from '../analytics';\n\nexport async function pay(cart: Cart) {\n  const order = await submit(cart);\n  track('paid', order.id);\n  return redirectAfterPayment(order);\n}\n\nfunction submit(cart: Cart) {\n  return post('/orders', cart);\n}\n";

/// The box as it is in `state`.
fn fill(agent_box: &mut ChatComposer, state: State, hint: &str, ctx: &mut ViewContext<ChatComposer>) {
    let mut chat = super::chat_composer::chat();
    if state == State::Waits {
        chat.waiting = vec![dragent_host::chat::Waiting {
            id: uuid::Uuid::from_u128(1),
            text: "Then add a test for a card that is refused".into(),
            files: Vec::new(),
            from: None,
        }];
    }
    let command = |name: &str, about: &str, skill| dragent_host::chat::AgentCommand {
        name: name.into(),
        about: about.into(),
        hint: None,
        skill,
    };
    let blocks = if state == State::With { vec![(1, "npm test".to_string())] } else { Vec::new() };
    let now = ComposerState {
        chat: Some(chat),
        agent: "claude".into(),
        working: WORKS.contains(&state) && !matches!(state, State::Fixed | State::Team),
        can_steer: true,
        steer_on_enter: true,
        asks: Some(hint.into()),
        commands: vec![command("review", "Review the changes in this folder", false), command("deploy", "Put the site online", true)],
        compact: Some(Compact { blocks }),
        ..ComposerState::default()
    };
    agent_box.set_state(now, ctx);
    match state {
        State::With => {
            let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            agent_box.attach(vec![root.join("../brand/dragent-avatar-512.png"), root.join("Cargo.toml")], ctx);
            agent_box.quote("TypeError: redirectAfterPayment is not a function", ctx);
            agent_box.insert_text("Why does this fail, and is the picture of the page still right?", ctx);
        }
        State::Slash => agent_box.preview_slash(ctx),
        _ => {}
    }
}

impl Preview {
    pub(super) fn prepare_suggestion(&mut self, state: State, dark: bool, narrow: bool, ctx: &mut ViewContext<Self>) {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let hint = if matches!(state, State::Asking | State::Slash) { "Ask Claude about this terminal…" } else if matches!(state, State::Working | State::Waits | State::Steps | State::WantsRun | State::WantsRisky | State::WantsChange | State::Question) { "Tell Claude something while it works…" } else { "Write back to Claude…" };
        let (ui, mono) = (self.ui, self.code);
        let agent_box = ctx.add_typed_action_view(|ctx| ChatComposer::new(theme, ComposerFonts { ui, mono }, ctx));
        ctx.update_view(&agent_box, |agent_box, ctx| {
            fill(agent_box, state, hint, ctx);
            if narrow {
                agent_box.preview_wrap(250.0, ctx);
            }
        });
        self.chat_composer = Some(agent_box);
        ctx.notify();
    }

    fn suggestion(&self, state: State) -> Option<Suggestion> {
        let command = |title: &str, more: &str, command: &str| {
            let offer = Offer { title: title.into(), text: format!("{title}.\n\n{more}"), what: What::Run(command.into()) };
            Some(Answer { offer, changes: Vec::new(), hidden: 0 })
        };
        let change = || {
            let mut after = BEFORE.replace("redirectAfterPayment(order)", "finishPayment(order)");
            after = after.replace("import { track }", "import { finishPayment } from './finish';\nimport { track }");
            let offer = Offer {
                title: "Call finishPayment instead of redirectAfterPayment".into(),
                text: "The helper was renamed last week and `payment.ts` still uses the old name.".into(),
                what: What::Edit(Vec::new()),
            };
            let mut changes = vec![Change {
                file: "/demo/src/checkout/payment.ts".into(),
                name: "src/checkout/payment.ts".into(),
                before: Some(BEFORE.into()),
                after,
            }];
            if state == State::Whole {
                changes.push(Change {
                    file: "/demo/src/checkout/finish.ts".into(),
                    name: "src/checkout/finish.ts".into(),
                    before: None,
                    after: (1..=14).map(|n| format!("export const step{n} = {n};\n")).collect(),
                });
            }
            Some(Answer { offer, changes, hidden: 0 })
        };
        let agent = Some(match state {
            State::StartsFresh => crate::workspace::PromptAgent::OpenCode,
            _ => crate::workspace::PromptAgent::Claude,
        });
        let (stage, answer) = match state {
            State::Failed | State::Account => return None,
            State::Fixed | State::Background | State::Undone | State::StillFails | State::Pictures | State::Opened | State::GoingBack | State::StartsFresh | State::WhileItWorks | State::TakenBack => {
                let offer = Offer {
                    title: "Called finishPayment instead of redirectAfterPayment".into(),
                    text: match state {
                        State::StillFails => "The renamed helper is fixed. One test still fails: it expects the old receipt text, and I can’t tell which text is right.".into(),
                        _ => "Checkout works again: `payment.ts` calls `finishPayment` now.\n\nThe helper was renamed last week and this file still used the old name. All 12 tests pass.".into(),
                    },
                    what: What::Words,
                };
                (Stage::Ready, Some(Answer { offer, changes: Vec::new(), hidden: 0 }))
            }
            State::Team | State::TeamDone | State::Made => {
                let (title, more) = match state {
                    State::Team => ("Three workers build the payment feature", "I check each part when it is done, then put them together here."),
                    State::TeamDone => ("The payment feature is ready", "All three parts are in your folder, uncommitted. The 48 tests pass."),
                    _ => ("Codex builds the login page in a workspace of its own", ""),
                };
                let offer = Offer { title: title.into(), text: format!("{title}.\n\n{more}"), what: What::Words };
                (Stage::Ready, Some(Answer { offer, changes: Vec::new(), hidden: 0 }))
            }
            State::Long => {
                let offer = Offer { title: "The backend of Acme".into(), text: LONG.into(), what: What::Words };
                (Stage::Ready, Some(Answer { offer, changes: Vec::new(), hidden: 0 }))
            }
            State::Stopped => (Stage::Stopped, None),
            State::Working | State::Waits | State::Steps | State::WantsRun | State::WantsRisky | State::WantsChange | State::Question => {
                (Stage::Looking, None)
            }
            State::Looking | State::Thinking | State::Writes => (Stage::Looking, None),
            State::Asking | State::With | State::Slash => (Stage::Asking, None),
            State::Nobody => (Stage::Trouble("Claude Code isn’t ready to help. Sign in to it and turn it on, or choose another agent in Settings → Agent.".into()), None),
            State::Command | State::Small => (Stage::Ready, command(
                "Install the missing packages",
                "node_modules is out of date: package.json asks for vitest 3 and the folder has none.",
                "npm install && npm test",
            )),
            State::Risky => (Stage::Ready, command(
                "Remove the files git doesn’t know",
                "Everything untracked in this folder goes, 3 files and 1 folder.",
                "git clean -fd",
            )),
            State::Change | State::Whole => (Stage::Ready, change()),
            State::Written => (Stage::Written, change()),
            State::Words => (Stage::Ready, Some(Answer {
                offer: Offer {
                    title: "Port 3000 is used by the dev server".into(),
                    text: "**Port 3000 is used by the dev server.** You started it in this folder 20 minutes ago with `npm run dev`. It is safe to stop with Ctrl+C in that tab.".into(),
                    what: What::Words,
                },
                changes: Vec::new(),
                hidden: 2,
            })),
            State::Trouble => (Stage::Trouble("Claude has reached its usage limit. It opens again at 4:00 PM.".into()), None),
        };
        let team = matches!(state, State::Team | State::TeamDone);
        let asked = team || matches!(state, State::Long | State::Writes | State::Thinking | State::Risky | State::Words | State::Made | State::Pictures);
        let mut work = if WORKS.contains(&state) { work(state) } else { Work::default() };
        if let (Some(answer), false) = (&answer, work.said.is_empty() || state == State::Long) {
            work.said.push(Said { after: work.steps.len(), text: answer.offer.text.clone() });
        }
        Some(Suggestion {
            answer,
            block: (!asked && state != State::Nobody).then(|| (1, "npm test".into())),
            files: match state {
                State::Pictures => vec![picture("sketch.png", 640, 480, 20), "/demo/notes/brief.md".into(), "/demo/notes/old-plan.pdf".into()],
                _ => Vec::new(),
            },
            gone: state == State::TakenBack,
            words: asked.then(|| match state {
                State::Pictures => "make the button on the home page red, like in this sketch".into(),
                State::Long | State::Writes => "what is this project all about?".into(),
                _ if team => "build the payment feature with a team".into(),
                State::Made => "create a workspace for the login page and let codex build it".into(),
                _ => "what is using port 3000, and can I stop it?".into(),
            }),
            added: match state {
                State::Steps => vec![Added { steps: 3, said: 2, words: "use the new receipt text too".into(), files: Vec::new() }],
                _ => Vec::new(),
            },
            crews: crews(state),
            small: state == State::Small,
            whole: matches!(state, State::Whole | State::Steps | State::Fixed),
            opened: if matches!(state, State::StillFails | State::Opened) { vec![0] } else { Vec::new() },
            turn: 1,
            works: WORKS.contains(&state),
            work,
            ..Suggestion::new(agent, stage)
        })
    }

    pub(super) fn suggestion_preview(&self, state: State, dark: bool, narrow: bool) -> Box<dyn Element> {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let width = if narrow { 460.0 } else { 900.0 };
        let shimmers = RefCell::new(HashMap::new());
        let diagrams = RefCell::new(HashMap::new());
        let card = self.suggestion(state);
        let ctx = crate::terminal::render::BlockRenderContext {
            entry_hint: None,
            link_hint: None,
            hovered_link: None,
            dir_hover: Default::default(),
            mouse_states: &self.hovers,
            shimmer_states: &shimmers,
            diagram_states: &diagrams,
            content_width_px: width,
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
            fixing: (state == State::Looking).then_some(1),
        };
        let printed = |text: &str, color| {
            Text::new(text.to_string(), self.code, crate::theme::text_size(13.0)).with_color(color).finish()
        };
        let mut head = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(printed("❯ npm test", theme.main_text()));
        if let Some(fix) = crate::terminal::render::block_list_header::render_fix_button(1, &ctx) {
            head = head.with_child(fix);
        }
        let output = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(head.finish())
            .with_child(printed("FAIL  src/checkout/payment.test.ts\n  TypeError: redirectAfterPayment is not a function\n\nTests: 1 failed, 11 passed, 12 total", theme.sub_text()));
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Container::new(output.finish()).with_horizontal_padding(14.0).with_vertical_padding(14.0).finish());
        if let (Some(card), Some(field)) = (&card, &self.chat_composer) {
            use State::*;
            // Done: a block among the commands, and one that was read.
            let block = matches!(state, Command | Risky | Change | Whole | Written | Words | Trouble | Fixed | StillFails | Background | Stopped | Undone | TeamDone | Made | Long | Pictures | Opened | GoingBack | StartsFresh | WhileItWorks | TakenBack);
            let live = card.is_live();
            let card = Card {
                card,
                ctx: &ctx,
                field,
                scroll: self.scroll.clone(),
                running: false,
                on: block.then_some(1),
                keys: true,
            };
            let show = show(state);
            if block {
                column = column.with_child(card.block(Some(252_000), Some(&show)));
                let after = printed("❯ git status\nOn branch main, nothing to commit", theme.sub_text());
                column = column.with_child(
                    Container::new(after).with_padding_left(28.0).with_vertical_padding(18.0).finish(),
                );
            } else {
                if live {
                    let row = Card { on: Some(1), keys: false, scroll: self.scroll.clone(), card: card.card, ctx: &ctx, field, running: false };
                    column = column.with_child(row.block(None, Some(&show)));
                }
                column = column.with_child(card.render());
            }
        }
        if state == State::Account {
            column = column.with_child(crate::terminal::suggestion::account::card(&ctx));
        }
        use crate::terminal::suggestion::spoken::Meant;
        let (typed, meant) = match state {
            State::Failed => ("❯ create a workspace for the login page", Meant::Agent),
            State::Words => ("❯ make the button on the home page red", Meant::Either),
            _ => ("❯ ", Meant::Shell),
        };
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Expanded::new(1.0, printed("~/acme-app", theme.sub_text())).finish())
            .with_child(ask_button(Some(crate::workspace::PromptAgent::Claude), &ctx, meant));
        let input = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(row.finish())
            .with_child(printed(typed, theme.main_text()));
        column = column.with_child(
            Container::new(input.finish())
                .with_background_color(theme.pane_surface())
                .with_border(Border::top(1.0).with_border_color(theme.outline()))
                .with_horizontal_padding(14.0)
                .with_vertical_padding(8.0)
                .finish(),
        );
        ConstrainedBox::new(Container::new(column.finish()).with_background_color(theme.content_background()).finish())
            .with_width(width)
            .finish()
    }
}
