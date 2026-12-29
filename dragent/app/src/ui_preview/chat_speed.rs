//! How much work a long chat is for the window: `DRAGENT_PREVIEW_SPEED=1`
//! opens one, then leaves it alone, streams a reply into it, types, and
//! scrolls. Prints the processor time and the frames of each and exits.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dragent_host::chat::{
    Access, AgentCommand, Chat, ChatAnswer, ChatEvent, ChatNews, ChatRequest, ChatState, Entry,
    More, TurnEnd,
};
use dragent_host::client::ChatFollow;
use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::ViewContext;
use warpui_core::frame_stats::{snapshot, FrameStageSnapshot};

use super::chat_rows::{command, read, Log};
use super::Preview;
use crate::chat::tab::link::Host;
use crate::chat::tab::view::Opening;
use crate::chat::tab::{Address, ChatTabView};
use crate::theme::Theme;

const CHAT: Uuid = Uuid::from_u128(7);
const TURNS: u128 = 60;
const STAGES: [&str; 4] = ["idle", "streaming", "typing", "scrolling"];
/// Each stage's length; the first counts only once the window has settled.
const STAGE: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_secs(3);

/// A reply as agents write them.
const REPLY: &str = "I found it. The **tour** asks for the sidebar in [tour.ts](src/tour/tour.ts) before it is open, so `visible()` returns `false` and step 3 is skipped.\n\n## What I changed\n\n- `steps()` opens the sidebar first\n- `visible()` waits for steps that have a `before`\n- the test in `src/tour/tour.test.ts` closes the sidebar — “the closed case” → and expects *five* steps\n\n```ts\nexport function steps(app: App): Step[] {\n  return [\n    { target: 'new-tab', text: 'Open a tab' },\n    { target: 'sidebar', text: 'Your files', before: () => app.sidebar.open() },\n  ];\n}\n\nexport function visible(step: Step): boolean {\n  return step.before !== undefined || find(step.target) !== null;\n}\n```\n\n| File | Lines | Why |\n| --- | --- | --- |\n| `src/tour/tour.ts` | +7 -3 | opens the sidebar |\n| `src/tour/tour.test.ts` | +18 | the closed case |\n| `CHANGELOG.md` | +1 | noted |\n\nRun `npm test -- tour` to check it yourself — it’s quick… See https://example.com/docs/tour for how steps are described.\n\n";

/// Whose chat it is: `DRAGENT_SPEED_AGENT=agy`.
fn agent() -> String {
    std::env::var("DRAGENT_SPEED_AGENT").unwrap_or_else(|_| "claude".into())
}

struct Long {
    write: Arc<AtomicBool>,
}

impl Long {
    fn log() -> Vec<Entry> {
        let mut log = Log::new();
        for turn in 0..TURNS {
            log.you(Uuid::from_u128(1_000 + turn), "The product tour skips step 3 when the sidebar is closed. Find out why and fix it, then run the tour tests.", &[]);
            for step in 0..4 {
                let id = format!("t{turn}-{step}");
                log.tool(if step % 2 == 0 {
                    read(&id, "/work/acme-app/src/tour/tour.ts")
                } else {
                    command(&id, "npm test -- tour")
                });
                log.done(
                    &id,
                    "ok 1 opens a tab\nok 2 splits it\nok 3 your files\n",
                    Some(0),
                );
            }
            log.say(&format!("r{turn}"), &REPLY.repeat(6));
            log.after(
                1,
                ChatEvent::TurnEnded {
                    end: TurnEnd::Finished,
                },
            );
            log.turn += 1;
        }
        log.entries
    }

    fn chat(&self, state: ChatState) -> Chat {
        let command = |n: usize| AgentCommand {
            name: format!("a-command-of-the-agent-{n}"),
            about: "What it does, in a sentence".into(),
            hint: None,
            skill: n % 2 == 0,
        };
        Chat {
            id: CHAT,
            workspace: None,
            folder: "/work/acme-app".into(),
            agent: agent(),
            account: "system".into(),
            session: None,
            title: "Shorten the tour".into(),
            model: None,
            effort: None,
            access: Access::Full,
            created_at_ms: 0,
            updated_at_ms: 0,
            state,
            waiting: Vec::new(),
            paused: None,
            sign_ins: Vec::new(),
            more: More {
                commands: (0..120).map(command).collect(),
                ..Default::default()
            },
        }
    }
}

impl Host for Long {
    fn chat(&self, _: ChatRequest) -> Result<ChatAnswer, String> {
        Ok(ChatAnswer::Entries {
            entries: Self::log(),
            more: false,
        })
    }

    fn follow(
        &self,
        _: Uuid,
        _: u64,
        follow: &ChatFollow,
        on_news: &mut dyn FnMut(ChatNews),
    ) -> Result<(), String> {
        on_news(ChatNews::Chat(self.chat(ChatState::Idle)));
        let mut seq = Self::log().last().map_or(0, |entry| entry.seq);
        let turn = TURNS as u64 + 1;
        let mut say = |event: ChatEvent, on_news: &mut dyn FnMut(ChatNews)| {
            seq += 1;
            let at_ms = chrono::Utc::now().timestamp_millis();
            let entries = vec![Entry {
                seq,
                turn,
                at_ms,
                event,
            }];
            on_news(ChatNews::Entries {
                chat: CHAT,
                entries,
            });
        };
        let mut words = REPLY.split_inclusive(' ').cycle();
        let mut writing = false;
        while !follow.is_stopped() {
            // About fifty words a second, as fast agents write.
            std::thread::sleep(Duration::from_millis(20));
            let write = self.write.load(Ordering::Relaxed);
            if write != writing {
                writing = write;
                let state = if write {
                    ChatState::Working
                } else {
                    ChatState::Idle
                };
                on_news(ChatNews::Chat(self.chat(state)));
                if write {
                    say(ChatEvent::TurnStarted, on_news);
                } else {
                    say(
                        ChatEvent::TurnEnded {
                            end: TurnEnd::Finished,
                        },
                        on_news,
                    );
                }
            }
            if write {
                let text = words.next().unwrap_or_default().to_string();
                say(
                    ChatEvent::Text {
                        reply: "now".into(),
                        text,
                    },
                    on_news,
                );
            }
        }
        Ok(())
    }

    fn account(&self, _: &str, _: &Path) -> Result<String, String> {
        Ok("system".into())
    }

    fn installed(&self, _: &str) -> bool {
        true
    }
}

/// Processor time this program has used.
fn used() -> Duration {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    let of = |t: libc::timeval| {
        Duration::from_secs(t.tv_sec as u64) + Duration::from_micros(t.tv_usec as u64)
    };
    of(usage.ru_utime) + of(usage.ru_stime)
}

pub(super) struct Run {
    stage: usize,
    began: Instant,
    used: Duration,
    frames: FrameStageSnapshot,
    steps: u32,
    /// The longest a step was kept waiting by the window's other work.
    late: Duration,
    write: Arc<AtomicBool>,
}

/// macOS draws no window that others cover: keep this one over them, in every
/// space, hardly to be seen and letting every click through.
#[cfg(target_os = "macos")]
fn stay_in_view() {
    use objc2_app_kit::{NSApplication, NSWindowCollectionBehavior};
    let Some(main) = objc2_foundation::MainThreadMarker::new() else {
        return;
    };
    for window in NSApplication::sharedApplication(main).windows().iter() {
        window.setLevel(25);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        window.setIgnoresMouseEvents(true);
        window.setAlphaValue(0.05);
        window.orderFrontRegardless();
    }
}

impl Preview {
    pub(super) fn begin_speed(&mut self, ctx: &mut ViewContext<Self>) {
        #[cfg(target_os = "macos")]
        stay_in_view();
        crate::chat::tab::note_width(900.0);
        let (ui, mono) = (self.ui, self.code);
        let write = Arc::new(AtomicBool::new(false));
        let host = Arc::new(Long {
            write: write.clone(),
        });
        self.chat_tab = Some(ctx.add_typed_action_view(move |ctx| {
            let opening = Opening {
                pane_uuid: Uuid::from_u128(70),
                folder: "/work/acme-app".into(),
                project_root: None,
                address: Address {
                    chat: Some(CHAT),
                    agent: agent(),
                    reading: None,
                    seen: 0,
                },
            };
            let mut view = ChatTabView::new(opening, host, Theme::light(), ui, mono, ctx);
            view.set_theme(Theme::dark(), ctx);
            view
        }));
        ctx.spawn(Timer::after(SETTLE), move |view, _, ctx| {
            let run = Run {
                stage: 0,
                began: Instant::now(),
                used: used(),
                frames: snapshot(),
                steps: 0,
                late: Duration::ZERO,
                write,
            };
            view.speed_step(run, ctx);
        });
    }

    /// `DRAGENT_PREVIEW_SPEED=still`: only what the scene chosen with
    /// `DRAGENT_PREVIEW_ONLY` costs while nobody touches it.
    pub(super) fn begin_still_speed(&mut self, ctx: &mut ViewContext<Self>) {
        #[cfg(target_os = "macos")]
        stay_in_view();
        ctx.spawn(Timer::after(SETTLE), |_, _, ctx| {
            let (began, before, was) = (Instant::now(), used(), snapshot());
            ctx.spawn(Timer::after(STAGE), move |_, _, _| {
                let (took, now) = (began.elapsed().as_secs_f64(), snapshot());
                let frames = (now.scenes - was.scenes).max(1);
                let each = |now: u64, was: u64| (now - was) as f64 / 1_000.0 / frames as f64;
                println!(
                    "still      cpu {:>5.1}%  frames {frames:>4}  each: render {:>5.2} layout {:>6.2} paint {:>5.2} encode {:>5.2} ms",
                    (used() - before).as_secs_f64() / took * 100.0,
                    each(now.render_us, was.render_us),
                    each(now.layout_us, was.layout_us),
                    each(now.paint_us, was.paint_us),
                    each(now.encode_us, was.encode_us),
                );
                std::process::exit(0);
            });
        });
    }

    /// What the window showed at the end of a stage.
    fn picture_of(&self, stage: &str, ctx: &mut ViewContext<Self>) {
        let (save, path) = (self.save, self.out.join(format!("speed-{stage}.png")));
        if let Some(window) = ctx.windows().platform_window(self.window_id) {
            window
                .as_ctx()
                .request_frame_capture(Box::new(move |frame| {
                    if let Err(error) = save(frame, &path) {
                        eprintln!("{error}");
                    }
                }));
        }
    }

    fn speed_step(&mut self, mut run: Run, ctx: &mut ViewContext<Self>) {
        let took = run.began.elapsed();
        if took >= STAGE {
            let now = snapshot();
            let was = run.frames;
            let frames = (now.scenes - was.scenes).max(1);
            let each = |now: u64, was: u64| (now - was) as f64 / 1_000.0 / frames as f64;
            println!(
                "{:<10} cpu {:>5.1}%  frames {:>4}  each: render {:>5.2} layout {:>6.2} paint {:>5.2} encode {:>5.2} ms  latest {:>4} ms",
                STAGES[run.stage],
                (used() - run.used).as_secs_f64() / took.as_secs_f64() * 100.0,
                now.scenes - was.scenes,
                each(now.render_us, was.render_us),
                each(now.layout_us, was.layout_us),
                each(now.paint_us, was.paint_us),
                each(now.encode_us, was.encode_us),
                run.late.as_millis(),
            );
            self.picture_of(STAGES[run.stage], ctx);
            run.stage += 1;
            if run.stage == STAGES.len() {
                ctx.spawn(Timer::after(Duration::from_millis(500)), |_, _, _| {
                    std::process::exit(0)
                });
                return;
            }
            run.write
                .store(STAGES[run.stage] == "streaming", Ordering::Relaxed);
            run = Run {
                began: Instant::now(),
                used: used(),
                frames: now,
                steps: 0,
                late: Duration::ZERO,
                ..run
            };
        }
        let stage = STAGES[run.stage];
        if let Some(chat) = self.chat_tab.clone() {
            let steps = run.steps;
            chat.update(ctx, |chat, ctx| chat.speed_step(stage, steps, ctx));
        }
        run.steps += 1;
        // Ten letters a second; a wheel or trackpad speaks every frame.
        let wait = Duration::from_millis(if stage == "typing" { 100 } else { 16 });
        let due = Instant::now() + wait;
        ctx.spawn(Timer::after(wait), move |view, _, ctx| {
            run.late = run.late.max(due.elapsed());
            view.speed_step(run, ctx);
        });
    }
}
