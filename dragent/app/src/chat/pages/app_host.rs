//! The host side of an app an MCP tool comes with (MCP Apps, SEP-1865).
//!
//! The app expects a host around it: it talks to `window.parent` in JSON-RPC
//! over `postMessage`. A page here runs as the top document of its own web
//! view, so [`script`] stands in for that parent: it answers the handshake
//! with the theme and the tool's input and result, turns the app's size and
//! link messages into the bridge's own, and refuses everything else. An app
//! may show, not act: it gets no network either (the page's policy is kept
//! exactly as it is).

use serde_json::{json, Value};

use crate::theme::Theme;

/// The newest version of the apps protocol known here.
pub const PROTOCOL: &str = "2026-01-26";

/// What an app is told when it starts, and where its HTML is.
#[derive(Clone, Debug, PartialEq)]
pub struct AppParts {
    /// The page its HTML is kept as.
    pub page: uuid::Uuid,
    /// The MCP server's name.
    pub service: String,
    /// The tool's name.
    pub title: String,
    pub input: Value,
    /// An MCP `CallToolResult`.
    pub result: Value,
}

impl AppParts {
    /// The service's name, then the tool's.
    pub fn heading(&self) -> String {
        format!("{} · {}", self.service, self.title.replace('_', " "))
    }

    /// The app's HTML with its host in front of it.
    pub fn running(&self, html: &str, theme: &Theme) -> String {
        format!("<script>{}</script>{html}", script(&self.input, &self.result, theme))
    }
}

/// `value` as JavaScript, safe inside a `<script>`.
fn literal(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "null".into())
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// What an app is told about where it is.
fn context(theme: &Theme) -> Value {
    json!({
        "theme": if theme.is_dark { "dark" } else { "light" },
        "displayMode": "inline",
        "availableDisplayModes": ["inline"],
        "locale": crate::i18n::active_locale(),
        "platform": "desktop",
        // The shell's own, which follow a change of theme.
        "styles": {"variables": {
            "--color-background-primary": "var(--dragent-background)",
            "--color-background-secondary": "var(--dragent-card)",
            "--color-background-tertiary": "var(--dragent-card-2)",
            "--color-text-primary": "var(--dragent-foreground)",
            "--color-text-secondary": "var(--dragent-muted)",
            "--color-text-tertiary": "var(--dragent-faint)",
            "--color-border-primary": "var(--dragent-border)",
        }},
    })
}

/// The script that stands in for the app's host.
///
/// App and host are one window here, so each hears what it says itself. What
/// the app says is stopped before its own listener takes it for a question.
pub fn script(input: &Value, result: &Value, theme: &Theme) -> String {
    HOST.replace("@protocol@", &literal(&PROTOCOL.into()))
        .replace("@context@", &literal(&context(theme)))
        // Last: what is in them is never looked through again.
        .replace("@tool@", &literal(&json!({"input": input, "result": result})))
}

const HOST: &str = r#"(() => {
  if (window.__dragentAppTheme) return;
  const context = @context@, tool = @tool@;
  const ipc = window.ipc;
  const say = (message) => { try { ipc.postMessage(JSON.stringify(message)); } catch (_) {} };
  const post = (message) => window.postMessage({ jsonrpc: '2.0', ...message }, '*');
  const FROM_HOST = ['ui/notifications/tool-input', 'ui/notifications/tool-result', 'ui/notifications/host-context-changed'];
  let told = false;
  window.__dragentAppTheme = (theme) => {
    context.theme = theme;
    if (told) post({ method: FROM_HOST[2], params: { theme } });
  };
  const heard = {
    'ui/notifications/initialized': () => {
      if (told) return;
      told = true;
      post({ method: FROM_HOST[0], params: { arguments: tool.input } });
      post({ method: FROM_HOST[1], params: tool.result });
    },
    'ui/notifications/size-changed': (params) => {
      const height = Number(params.height);
      if (isFinite(height) && height > 0) say({ kind: 'height', height });
    },
  };
  const answers = {
    'ui/initialize': (params) => ({
      protocolVersion: String(params.protocolVersion || @protocol@),
      hostInfo: { name: 'Dragent', version: '1' },
      hostCapabilities: { openLinks: {} },
      hostContext: context,
    }),
    'ui/request-display-mode': () => ({ mode: 'inline' }),
    'ui/open-link': (params) => {
      const url = String(params.url || '');
      if (!/^https?:\/\//i.test(url)) throw new Error('Only web links open.');
      say({ kind: 'link', url });
      return {};
    },
    ping: () => ({}),
  };
  const own = (table, name) => (Object.prototype.hasOwnProperty.call(table, name) ? table[name] : null);
  addEventListener('message', (event) => {
    const message = event.data;
    if (event.source !== window || !message || message.jsonrpc !== '2.0') return;
    const { method, id } = message, params = message.params || {};
    if (typeof method !== 'string' || FROM_HOST.includes(method)) return;
    event.stopImmediatePropagation();
    if (id === undefined || id === null) {
      const hear = own(heard, method);
      if (hear) hear(params);
      return;
    }
    const answer = own(answers, method);
    if (!answer) return post({ id, error: { code: -32601, message: 'Method not found' } });
    try { post({ id, result: answer(params) }); }
    catch (error) { post({ id, error: { code: -32602, message: String(error.message) } }); }
  });
})();"#;

/// Follow a theme change in a running app, without a reload.
pub fn theme_script(theme: &Theme) -> String {
    let theme = if theme.is_dark { "dark" } else { "light" };
    format!("window.__dragentAppTheme && window.__dragentAppTheme('{theme}');")
}

#[cfg(test)]
mod tests {
    use super::super::document;
    use super::*;

    #[test]
    fn the_script_has_what_the_app_is_told() {
        let script = script(&json!({"from": "@context@"}), &json!({"content": []}), &Theme::light());
        assert!(script.contains(r#"{"input":{"from":"@context@"},"result":{"content":[]}}"#));
        assert!(script.contains(r#""theme":"light""#));
        assert!(!script.contains("@protocol@") && script.contains(PROTOCOL));
        assert!(theme_script(&Theme::dark()).contains("__dragentAppTheme('dark')"));
    }

    #[test]
    fn nothing_a_tool_says_can_end_the_script() {
        let script = script(
            &json!({"q": "</script><script>alert(1)</script>"}),
            &json!({"text": "</SCRIPT>"}),
            &Theme::dark(),
        );
        assert!(!script.to_lowercase().contains("</script>"));
    }

    #[test]
    fn the_host_comes_before_the_app_and_the_policy_stays() {
        let app = AppParts {
            page: uuid::Uuid::nil(),
            service: "maps".into(),
            title: "plan_route".into(),
            input: json!({}),
            result: json!({}),
        };
        assert_eq!(app.heading(), "maps · plan route");
        let theme = Theme::dark();
        let page = document::wrap(&app.running("<p>app</p>", &theme), &theme);
        assert!(page.contains("default-src 'none'"));
        let host = page.find("ui/initialize").expect("the host");
        assert!(host < page.find("<p>app</p>").expect("the app"));
    }
}
