//! The document a page runs in: our own shell around the agent's HTML.
//!
//! The agent writes a fragment or a whole page; either way it runs with a
//! strict Content-Security-Policy (`default-src 'none'`, inline styles and
//! scripts only, media as `data:`) and a small bridge that reports nothing
//! but its height, an opened link, an opened image, a choice that was clicked,
//! Escape, that it was used, and scrolling it has no use for.
//!
//! Our part always comes first, before a single byte of the agent's: a policy
//! anywhere but in the head would be ignored. The parser then takes a whole
//! page's own `<html>`, `<head>` and `<body>` tags as it finds them.

use warpui::color::ColorU;

use crate::i18n::translate;
use crate::theme::Theme;

/// The most one page may have: 2 MB of HTML, as it is saved with the chat, and
/// for an app what its tool was given and answered. Anything larger is refused
/// with a plain message.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;

/// What the page may load and do: no network, no frames, no forms, no objects,
/// no base address. New windows and navigation are refused by the web view.
const POLICY: &str = "default-src 'none'; \
style-src 'unsafe-inline'; \
script-src 'unsafe-inline'; \
img-src data:; \
font-src data:; \
media-src data:; \
connect-src 'none'; \
frame-src 'none'; \
child-src 'none'; \
worker-src 'none'; \
object-src 'none'; \
form-action 'none'; \
base-uri 'none'; \
manifest-src 'none'";

/// What a page reports, and nothing else.
///
/// The height is what the page holds, not the room it was given: a page
/// shorter than its view still reports its own height, so it can shrink too.
/// `floor` keeps one whose content sticks out of its body from flipping
/// between two heights.
const BRIDGE: &str = r#"(() => {
  if (window.__dragentMeasure) return;
  const ipc = window.ipc;
  const post = (message) => { try { ipc.postMessage(JSON.stringify(message)); } catch (_) {} };
  for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection', 'WebTransport', 'WebSocket', 'EventSource']) {
    try { Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false }); } catch (_) {}
  }
  let last = -1, waiting = false, floor = 0;
  const content = () => {
    const root = document.documentElement, body = document.body;
    if (!root || !body) return -1;
    if (root.scrollHeight > innerHeight + 1) { floor = root.scrollHeight; return floor; }
    let end = body.getBoundingClientRect().bottom + (parseFloat(getComputedStyle(body).marginBottom) || 0);
    for (const child of body.children) end = Math.max(end, child.getBoundingClientRect().bottom);
    return Math.max(Math.ceil(end + scrollY), Math.min(floor, root.scrollHeight));
  };
  const measure = () => {
    const height = content();
    if (height >= 0 && height !== last) { last = height; post({ kind: 'height', height }); }
  };
  // A page out of sight gets no animation frames: time does as well.
  const soon = () => {
    if (waiting) return;
    waiting = true;
    const now = () => { if (waiting) { waiting = false; measure(); } };
    requestAnimationFrame(now);
    setTimeout(now, 60);
  };
  window.__dragentMeasure = () => { last = -1; floor = 0; soon(); };
  const watch = () => {
    if (window.ResizeObserver) {
      const seen = new ResizeObserver(soon);
      seen.observe(document.documentElement);
      if (document.body) seen.observe(document.body);
    }
    if (window.MutationObserver) {
      new MutationObserver(soon).observe(document.documentElement, { childList: true, subtree: true, attributes: true, characterData: true });
    }
    soon();
  };
  addEventListener('DOMContentLoaded', watch);
  addEventListener('load', soon);
  addEventListener('resize', soon);
  const used = () => { floor = 0; post({ kind: 'used' }); soon(); };
  addEventListener('pointerdown', used, true);
  addEventListener('input', used, true);
  // A button with data-pick answers the question around it.
  const asked = (node) => {
    const around = node.closest('[data-question]');
    return (around && around.dataset.question) || document.title || 'Which one?';
  };
  window.__dragentPicked = (answers) => {
    for (const node of document.querySelectorAll('[data-pick]')) {
      const on = answers.some(([question, answer]) => question === asked(node).split(/\s+/).join(' ').trim() && answer === node.dataset.pick.split(/\s+/).join(' ').trim());
      node.toggleAttribute('data-picked', on);
      if (node.tagName === 'BUTTON') node.setAttribute('aria-pressed', String(on));
    }
  };
  const pathOf = (event) => (event.composedPath ? event.composedPath() : []);
  document.addEventListener('click', (event) => {
    const path = pathOf(event);
    const link = path.find((node) => (node.tagName === 'A' || node.tagName === 'a') && node.href);
    if (link) {
      const url = String(link.href.baseVal === undefined ? link.href : link.href.baseVal);
      // A place in the page itself.
      const own = link.getAttribute('href') || '';
      if (own.startsWith('#')) {
        event.preventDefault();
        const place = own.length > 1 && document.getElementById(decodeURIComponent(own.slice(1)));
        if (place) place.scrollIntoView();
        return;
      }
      event.preventDefault();
      post({ kind: 'link', url });
      return;
    }
    const choice = path.find((node) => node.dataset && node.dataset.pick);
    if (choice) {
      if (event.isTrusted) post({ kind: 'pick', question: asked(choice), answer: choice.dataset.pick });
      return;
    }
    if (event.defaultPrevented || path.some((node) => node.tagName === 'BUTTON' || node.onclick)) return;
    const image = path.find((node) => node.tagName === 'IMG' && node.src);
    if (image) post({ kind: 'image', url: image.src, width: image.naturalWidth || 0, height: image.naturalHeight || 0 });
  });
  document.addEventListener('submit', (event) => event.preventDefault(), true);
  addEventListener('keydown', (event) => {
    used();
    if (event.key === 'Escape' && !event.defaultPrevented) post({ kind: 'escape' });
  });
  // Scrolling nothing in the page can take moves the conversation.
  const takes = (node, by) => {
    if (!(node instanceof Element)) return false;
    const root = node === document.scrollingElement;
    if (!root && !/auto|scroll/.test(getComputedStyle(node).overflowY)) return false;
    if (node.scrollHeight <= node.clientHeight + 1) return false;
    return by < 0 ? node.scrollTop > 0 : node.scrollTop + node.clientHeight < node.scrollHeight - 1;
  };
  addEventListener('wheel', (event) => {
    if (event.defaultPrevented || event.ctrlKey || !event.deltaY) return;
    if (pathOf(event).some((node) => takes(node, event.deltaY))) return;
    const by = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? innerHeight : 1);
    post({ kind: 'wheel', by });
  }, { passive: true });
})();"#;

/// A page out of the conversation has a pane of its own, and was written for
/// the reply's width without any space around it. This gives it margins, and
/// in a wide pane a width that can be read, in the middle. One painted from
/// edge to edge, like a site's front page, keeps the whole pane; one with
/// margins of its own keeps those.
const ROOM: &str = r#"(() => {
  if (window.__dragentRoom) return;
  const clear = (color) => !color || color === 'transparent' || /[,/]\s*0\)$/.test(color);
  const paintedToTheEdges = (body, wide) => {
    const base = getComputedStyle(body).backgroundColor;
    const plain = [base, getComputedStyle(document.documentElement).backgroundColor];
    let level = [...body.children];
    for (let deep = 0; deep < 4 && level.length; deep++) {
      const next = [];
      for (const node of level) {
        const box = node.getBoundingClientRect();
        if (box.left > 1 || box.right < wide - 1 || box.height < 1) continue;
        const style = getComputedStyle(node);
        if (style.position === 'fixed') continue;
        const paint = style.backgroundImage !== 'none' || !(clear(style.backgroundColor) || plain.includes(style.backgroundColor));
        const frame = parseFloat(style.borderLeftWidth) || parseFloat(style.borderTopLeftRadius);
        if ((paint || node.tagName === 'IMG' || node.tagName === 'CANVAS') && !frame) return true;
        if (!paint) next.push(...node.children);
      }
      level = next.slice(0, 200);
    }
    return false;
  };
  // How far from the edges the page's own content begins.
  const own = (body) => {
    let left = Infinity, top = Infinity;
    const words = document.createTreeWalker(body, NodeFilter.SHOW_ELEMENT);
    for (let seen = 0, node = words.nextNode(); node && seen < 600; node = words.nextNode(), seen++) {
      const holds = [...node.childNodes].some((child) => child.nodeType === 3 && child.data.trim());
      const style = getComputedStyle(node);
      const drawn = holds || node.childElementCount === 0 || !clear(style.backgroundColor) || parseFloat(style.borderLeftWidth);
      if (!drawn || /SCRIPT|STYLE|TEMPLATE/.test(node.tagName)) continue;
      const box = node.getBoundingClientRect();
      if (!box.width || !box.height) continue;
      left = Math.min(left, box.left);
      top = Math.min(top, box.top + scrollY);
    }
    return { left: isFinite(left) ? Math.max(0, left) : 0, top: isFinite(top) ? Math.max(0, top) : 0 };
  };
  window.__dragentRoom = (on) => {
    const root = document.documentElement, body = document.body;
    if (!root || !body) return;
    const style = root.style;
    for (const name of ['padding-inline', 'padding-block', 'box-sizing']) style.removeProperty(name);
    root.toggleAttribute('data-open', on);
    const wide = root.clientWidth;
    if (on && !root.hasAttribute('data-full') && !body.hasAttribute('data-full') && !paintedToTheEdges(body, wide)) {
      const has = own(body);
      const side = Math.max(0, 24 - has.left);
      const column = has.left < 24 ? 'max(' + side + 'px, calc((100% - 1040px) / 2))' : '0px';
      style.setProperty('box-sizing', 'border-box');
      style.setProperty('padding-inline', column);
      style.setProperty('padding-block', Math.max(0, 24 - has.top) + 'px 32px');
    }
    if (window.__dragentMeasure) window.__dragentMeasure();
  };
})();"#;

/// The script that marks the choices of the page that are picked now: each a
/// question and an answer.
pub fn picked_script(picked: &[(String, String)]) -> String {
    let picked = serde_json::to_string(picked).unwrap_or_else(|_| "[]".into());
    format!("window.__dragentPicked && window.__dragentPicked({picked});")
}

/// The script that gives the page room of its own, or takes it back.
pub fn room_script(open: bool) -> String {
    format!("window.__dragentRoom && window.__dragentRoom({open});")
}

/// Script errors, for drawing a page out of sight while the agent fixes it.
/// The conversation ignores these messages.
const PREVIEW_BRIDGE: &str = r#"(() => {
  const ipc = window.ipc;
  const post = (message) => { try { ipc.postMessage(JSON.stringify({ kind: 'error', message })); } catch (_) {} };
  // What a page in the conversation doesn't have either.
  for (const name of ['localStorage', 'sessionStorage', 'indexedDB', 'caches']) {
    try {
      Object.defineProperty(window, name, { get() { throw new DOMException(name + ' is not there in a page.', 'SecurityError'); } });
    } catch (_) {}
  }
  addEventListener('error', (event) => {
    const line = event && event.lineno ? event.lineno - OUR_LINES : 0;
    const where = line > 0 ? ' (line ' + line + ')' : '';
    post(String((event && event.message) || '') + where);
  });
  addEventListener('unhandledrejection', (event) => post(String((event && event.reason) || '')));
  addEventListener('securitypolicyviolation', (event) => {
    post('Not allowed in a page: ' + (event.blockedURI || event.effectiveDirective) + '. Pack everything into the page.');
  });
  const error = console.error.bind(console);
  console.error = (...words) => { post(words.map(String).join(' ')); error(...words); };
})();"#;

fn hex(color: ColorU) -> String {
    if color.a == 255 {
        format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
    } else {
        format!(
            "rgba({}, {}, {}, {:.3})",
            color.r,
            color.g,
            color.b,
            color.a as f32 / 255.0
        )
    }
}

/// The app's colours, under our names and the plain ones a page may expect.
fn variables(theme: &Theme) -> String {
    let pairs = [
        ("--dragent-background", theme.content_background()),
        ("--dragent-foreground", theme.main_text()),
        ("--dragent-muted", theme.sub_text()),
        ("--dragent-faint", theme.disabled_text()),
        ("--dragent-card", theme.surface_1()),
        ("--dragent-card-2", theme.surface_2()),
        ("--dragent-border", theme.border()),
        ("--dragent-outline", theme.outline()),
        ("--dragent-accent", theme.accent),
        ("--dragent-accent-text", theme.accent_text()),
    ];
    let mut css = String::from(":root{");
    for (name, color) in pairs {
        let value = hex(color);
        css.push_str(&format!("{name}:{value};"));
        if let Some(short) = name.strip_prefix("--dragent-") {
            css.push_str(&format!("--{short}:{value};"));
        }
    }
    css.push_str(if theme.is_dark {
        "color-scheme:dark;"
    } else {
        "color-scheme:light;"
    });
    css.push('}');
    css
}

/// Bare elements look like the app even when the agent's page has no style
/// of its own. `:where` keeps every rule at zero specificity, so a page's own
/// CSS always wins.
const BASE: &str = r#"
:where(html) { -webkit-text-size-adjust: 100%; }
:where(body) { margin: 0; padding: 0; background: var(--dragent-background); color: var(--dragent-foreground);
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", ui-sans-serif, sans-serif;
  font-size: 13px; line-height: 1.5; overflow-wrap: anywhere; }
:where(a) { color: var(--dragent-accent); }
:where(code, pre, kbd, samp) { font-family: ui-monospace, "SF Mono", Menlo, Consolas, monospace; font-size: 0.92em; }
:where(pre) { margin: 0; padding: 8px 10px; background: var(--dragent-card); border-radius: 6px; overflow-x: auto; }
:where(img, svg, video, canvas) { max-width: 100%; }
:where(button, input, select, textarea) { font: inherit; color: inherit; }
:where(table) { border-collapse: collapse; }
:where(th, td) { padding: 4px 8px; border: 1px solid var(--dragent-border); text-align: left; }
:where([data-pick]) { cursor: pointer; }
:where([data-picked]) { outline: 2px solid var(--dragent-accent); outline-offset: 2px; }
:where(hr) { border: none; border-top: 1px solid var(--dragent-border); }
:where(blockquote) { margin: 0; padding-left: 10px; border-left: 2px solid var(--dragent-border); color: var(--dragent-muted); }
::-webkit-scrollbar { width: 8px; height: 8px; }
::-webkit-scrollbar-thumb { background: var(--dragent-outline); border-radius: 4px; }
"#;

/// Our part, before anything of the agent's.
fn front(theme: &Theme, scripts: &[&str]) -> String {
    let mut front = format!(
        "<!doctype html><meta charset=\"utf-8\">\
<meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<style>{}</style><style>{BASE}</style>",
        variables(theme)
    );
    for script in scripts {
        front.push_str(&format!("<script>{script}</script>"));
    }
    // Lines are counted from the agent's own first one.
    let lines = front.matches('\n').count();
    front.replace("OUR_LINES", &lines.to_string())
}

/// A plain page saying why nothing can be shown.
fn problem(theme: &Theme, title: &str, detail: &str) -> String {
    let title = escape(title);
    let detail = escape(detail);
    format!(
        "{}<main style=\"padding:14px 16px\"><strong style=\"font-size:14px\">{title}</strong>\
<div style=\"color:var(--dragent-muted);margin-top:4px\">{detail}</div></main>",
        front(theme, &[BRIDGE])
    )
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// The agent's fragment or whole page behind our part.
pub fn wrap(html: &str, theme: &Theme) -> String {
    wrap_with(html, theme, &[BRIDGE, ROOM])
}

/// The same, with script errors reported too, for an out-of-sight preview.
pub fn wrap_for_preview(html: &str, theme: &Theme) -> String {
    wrap_with(html, theme, &[BRIDGE, PREVIEW_BRIDGE])
}

fn wrap_with(html: &str, theme: &Theme, scripts: &[&str]) -> String {
    if html.len() > MAX_BYTES {
        return problem(
            theme,
            &translate("chat.page.too-large", "This page is too large to show."),
            &translate(
                "chat.page.too-large-detail",
                "A page can be up to 2 MB. Ask the agent for a smaller one.",
            ),
        );
    }
    format!("{}{html}", front(theme, scripts))
}

/// The script that swaps the shell's variables for `theme`'s, without a
/// reload: whatever the person had selected stays selected.
pub fn theme_script(theme: &Theme) -> String {
    let mut sets = String::new();
    for (name, color) in [
        ("--dragent-background", theme.content_background()),
        ("--dragent-foreground", theme.main_text()),
        ("--dragent-muted", theme.sub_text()),
        ("--dragent-faint", theme.disabled_text()),
        ("--dragent-card", theme.surface_1()),
        ("--dragent-card-2", theme.surface_2()),
        ("--dragent-border", theme.border()),
        ("--dragent-outline", theme.outline()),
        ("--dragent-accent", theme.accent),
        ("--dragent-accent-text", theme.accent_text()),
    ] {
        let value = hex(color);
        sets.push_str(&format!("set('{name}','{value}');"));
        if let Some(short) = name.strip_prefix("--dragent-") {
            sets.push_str(&format!("set('--{short}','{value}');"));
        }
    }
    let scheme = if theme.is_dark { "dark" } else { "light" };
    format!(
        "(() => {{ const root = document.documentElement; if (!root) return; \
const set = (name, value) => root.style.setProperty(name, value); \
{sets} root.style.colorScheme = '{scheme}'; }})();"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dark() -> Theme {
        Theme::dark()
    }

    #[test]
    fn a_fragment_gets_our_shell() {
        let page = wrap("<p>Hello</p>", &dark());
        assert!(page.starts_with("<!doctype html>"));
        assert!(page.contains("<p>Hello</p>"));
        assert!(page.contains("Content-Security-Policy"));
        assert!(page.contains("default-src 'none'"));
    }

    #[test]
    fn our_part_comes_before_anything_of_the_page() {
        for html in [
            "<!doctype html><html><head><title>T</title></head><body><h1>Hi</h1></body></html>",
            "<html><body><script>1</script></body></html>",
            "<!-- <head> --><header>Top</header><p>x</p>",
            "<script>const words = '<head>';</script><p>x</p>",
        ] {
            let page = wrap(html, &dark());
            assert!(page.ends_with(html));
            let before = &page[..page.len() - html.len()];
            assert!(before.contains("Content-Security-Policy"));
            // Nothing that ends the head: the policy stays in it.
            assert!(!before.contains("<body") && !before.contains("</head"));
        }
    }

    #[test]
    fn the_policy_forbids_the_network_frames_forms_objects_and_base() {
        for rule in [
            "default-src 'none'",
            "connect-src 'none'",
            "frame-src 'none'",
            "object-src 'none'",
            "form-action 'none'",
            "base-uri 'none'",
            "img-src data:",
            "font-src data:",
            "media-src data:",
        ] {
            assert!(POLICY.contains(rule), "missing {rule}");
        }
        assert!(!POLICY.contains("http:"));
    }

    #[test]
    fn the_bridge_reports_only_what_the_spec_allows() {
        for allowed in ["'height'", "'link'", "'image'", "'pick'", "'escape'", "'used'", "'wheel'"] {
            assert!(BRIDGE.contains(allowed), "missing {allowed}");
        }
        for refused in [
            "window.open",
            "fetch(",
            "localStorage",
            "unhandledrejection",
        ] {
            assert!(
                !BRIDGE.contains(refused),
                "bridge should not mention {refused}"
            );
        }
    }

    #[test]
    fn a_page_over_the_limit_is_refused_plainly() {
        let huge = "x".repeat(MAX_BYTES + 1);
        let page = wrap(&huge, &dark());
        assert!(page.contains("too large"));
        assert!(!page.contains(&huge[..1000]));
    }

    #[test]
    fn the_theme_script_swaps_variables_and_says_nothing_else() {
        let script = theme_script(&Theme::light());
        assert!(script.contains("--dragent-background"));
        assert!(script.contains("setProperty"));
        assert!(script.contains("colorScheme = 'light'"));
        assert!(!script.contains("location"));
        assert!(!script.contains("reload"));
        let dark = theme_script(&dark());
        assert!(dark.contains("colorScheme = 'dark'"));
        assert_ne!(script, dark);
    }

    #[test]
    fn the_variables_follow_the_theme() {
        let dark_page = wrap("", &Theme::dark());
        let light_page = wrap("", &Theme::light());
        assert!(dark_page.contains("--dragent-background"));
        assert_ne!(
            dark_page.split("--dragent-background").nth(1).unwrap()[..12].to_string(),
            light_page.split("--dragent-background").nth(1).unwrap()[..12].to_string()
        );
    }

    #[test]
    fn the_preview_bridge_adds_errors_but_the_page_bridge_does_not() {
        let page = wrap("", &dark());
        assert!(!page.contains("unhandledrejection"));
        let preview = wrap_for_preview("", &dark());
        assert!(preview.contains("unhandledrejection"));
        assert_eq!(preview.matches("<script>").count(), 2);
    }
}
