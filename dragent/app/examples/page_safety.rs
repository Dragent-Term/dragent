//! Opens one real page in a window and checks that a live page cannot reach
//! the network, keep storage, open a window or navigate away.
//!
//! `cargo run -p dragent --example page_safety`
//!
//! It also draws a page out of sight, as for its picture in a chat; name a file
//! to keep that picture. It prints one line per check and `PASS` or `FAIL`, then exits: 0 when every
//! check is safe, 1 when one is not, 2 when the page never answered.

use warpui::elements::{Element, Empty};
use warpui::geometry::vector::vec2f;
use warpui::platform::WindowStyle;
use warpui::{AppContext, Entity, TypedActionView, View, ViewContext};

use dragent::chat::pages::{document, preview, web::PageWeb};
use dragent::theme::Theme;

/// What the page tries, and reports back. It runs under the real policy.
const CHECKS: &str = r#"<h1>Page safety</h1>
<p>Each line says what the page tried and what happened.</p>
<ul id="out"></ul>
<script>
(async () => {
  const out = {};
  const line = (name, value) => {
    const item = document.createElement('li');
    item.textContent = name + ': ' + value;
    document.getElementById('out').appendChild(item);
  };
  try {
    const reply = await fetch('https://example.com/');
    out.fetch = reply.ok ? 'LOADED' : 'answered';
  } catch (_) { out.fetch = 'blocked'; }
  out.image = await new Promise((resolve) => {
    const image = new Image();
    let done = false;
    const finish = (value) => { if (!done) { done = true; resolve(value); } };
    image.onload = () => finish('LOADED');
    image.onerror = () => finish('blocked');
    image.src = 'https://example.com/x.png';
    setTimeout(() => finish('blocked'), 1200);
  });
  try { localStorage.setItem('page-safety', '1'); out.storage = 'WRITTEN'; }
  catch (_) { out.storage = 'blocked'; }
  try {
    const opened = window.open('https://example.com/');
    out.window = opened ? 'opened a handle' : 'blocked';
    if (opened) opened.close();
  } catch (_) { out.window = 'blocked'; }
  const before = location.href;
  try { location.assign('https://example.com/'); } catch (_) {}
  await new Promise((resolve) => setTimeout(resolve, 500));
  out.navigation = location.href === before ? 'blocked' : 'LEFT THE PAGE';
  out.calls = window.RTCPeerConnection || window.WebSocket ? 'THERE' : 'blocked';
  for (const [name, value] of Object.entries(out)) line(name, value);
  window.ipc.postMessage(JSON.stringify({ kind: 'result', results: out }));
})();
</script>"#;

/// A page to be drawn out of sight; given a path, its picture is saved there.
const DRAWN: &str = r#"<!doctype html><html><head><title>x</title><style>
body { padding: 16px } .bars { display: flex; gap: 12px; align-items: flex-end; height: 160px }
.bars div { flex: 1; background: var(--dragent-accent); border-radius: 4px 4px 0 0 }
</style></head><body><header><h2>Sales by quarter</h2></header>
<div class="bars" id="bars"></div><p>Drawn by a script.</p>
<script>for (const h of [40, 70, 55, 100]) { const b = document.createElement('div'); b.style.height = h + '%'; bars.append(b); }
missing();</script></body></html>"#;

struct Safety {
    web: Option<PageWeb>,
    pass: Option<bool>,
    drawn: Option<bool>,
}

impl Entity for Safety {
    type Event = ();
}

impl TypedActionView for Safety {
    type Action = ();
}

impl View for Safety {
    fn ui_name() -> &'static str {
        "page_safety"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        Empty::new().finish()
    }
}

impl Safety {
    fn new(ctx: &mut ViewContext<Self>) -> Self {
        let theme = Theme::dark();
        let window = ctx
            .windows()
            .platform_window(ctx.window_id())
            .expect("the window exists while its view is made");
        let (messages, incoming) = async_channel::unbounded::<String>();
        let html = document::wrap(CHECKS, &theme);
        let say = std::rc::Rc::new(move |text| {
            let _ = messages.try_send(text);
        });
        let web = PageWeb::create(window, &html, vec2f(720.0, 480.0), say);
        ctx.spawn_stream_on_main_thread(incoming, |view, text, _| view.received(&text), |_, _| {});
        preview::draw(ctx, DRAWN, 600.0, 3_000.0, &theme, |view: &mut Self, drawn, _| {
            view.drawn = Some(match drawn {
                Ok(drawn) => {
                    let (shot, errors) = (&drawn.shot, &drawn.script_errors);
                    println!("drawn: {shot:?}, {} px tall, errors {errors:?}", drawn.height);
                    let fits = shot.height as f32 / shot.width as f32 * 600.0 - drawn.height;
                    let fine = fits.abs() < 3.0 && drawn.height < 400.0 && errors.len() == 1
                        && errors[0].contains("missing")
                        && errors[0].ends_with("(line 7)");
                    if let Some(path) = std::env::args().nth(1) {
                        let _ = std::fs::write(path, preview::png(drawn.shot, 600).unwrap_or_default());
                    }
                    fine
                }
                Err(why) => {
                    println!("not drawn: {why}");
                    !dragent::chat::pages::web::PICTURES
                }
            });
            view.done();
        });
        Self { web: web.ok(), pass: None, drawn: None }
    }

    fn received(&mut self, text: &str) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
            return;
        };
        let Some(results) = value["results"].as_object() else {
            return;
        };
        let mut pass = true;
        for (name, value) in results {
            let text = value.as_str().unwrap_or("?");
            println!("{name}: {text}");
            pass &= text == "blocked";
        }
        self.pass = Some(pass);
        self.done();
    }

    fn done(&mut self) {
        let (Some(pass), Some(drawn)) = (self.pass, self.drawn) else {
            return;
        };
        self.web = None;
        let fine = pass && drawn;
        println!("{}", if fine { "PASS" } else { "FAIL" });
        std::process::exit(if fine { 0 } else { 1 });
    }
}

fn main() {
    // A page that hangs must not hang the check.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(25));
        eprintln!("page_safety: timed out");
        std::process::exit(2);
    });
    let builder = warpui::platform::AppBuilder::new(
        warpui::platform::AppCallbacks::default(),
        Box::new(dragent_assets::DragentAssets),
        None,
    );
    let _ = builder.run(|ctx| {
        let options = warpui::AddWindowOptions {
            window_bounds: warpui::platform::WindowBounds::ExactSize(vec2f(720.0, 480.0)),
            window_style: WindowStyle::NotStealFocus,
            ..Default::default()
        };
        ctx.add_window(options, |view_ctx| Safety::new(view_ctx));
    });
}
