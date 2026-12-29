//! Shared i18n contract mirror for desktop (t2 + t5 proof).
//!
//! Single source of truth for JS surfaces is `packages/i18n/locales.ts`;
//! this module mirrors it in std-only Rust (no new crate for v1) and
//! `scripts/i18n/check.py` fails on drift.
//!
//! Contract: PO files are canonical (stable `msgctxt` IDs, English `msgid`,
//! fuzzy/stale entries never compiled). `en` is the source language and the
//! universal fallback. Runtime catalogs are compiled artifacts, never
//! hand-edited. Full spec: `docs/design/i18n/contract.md` §§3–6, 7c.
//!
//! This module is the desktop proof of the contract:
//! - [`SUPPORTED_LOCALES`] / [`DEFAULT_LOCALE`] mirror `locales.ts`.
//! - Resolution precedence: persisted `ui_language` setting > OS locale
//!   (POSIX `LANG`/`LC_*`/`LANGUAGE` env, which the OS session sets) > `en`.
//! - `en` is bundled (fallback literals in code — no fetch); every other
//!   locale loads on demand via [`load_catalog_json`] (compiled
//!   `messages.json` output of `scripts/i18n/compile.py`).
//! - Missing/fuzzy/stale entries fall back to English: the compiler omits
//!   them, and the runtime treats a missing or empty entry as "use fallback".
//! - `en-XA`/`en-XB` are QA-only runtime transforms (supported set
//!   `pseudo-localization` pattern), never persisted or negotiated.
//!
//! ## Dual-instance pattern (main + scoped)
//!
//! supported set runs one i18n instance in main and one in the renderer, both built by
//! `createI18n` with different catalog loaders. The desktop equivalent:
//! a process-wide **main** locale+catalog ([`active_locale`] / [`translate`])
//! that every window reads on each render, plus scoped [`I18nInstance`]s for
//! tests or isolated surfaces (the "renderer" side). Locale switch is
//! [`set_main_ui_language`]: it updates the main active locale; callers
//! persist to settings and let all windows + native menu/tray re-read on the
//! next frame (in-app UI follows immediately; the native menu bar is rebuilt
//! from [`menu_text`] so a pre-init menu still shows English, never empty).
//!
//! ## non-React usage
//!
//! Outside React, calls `i18n._(msg)` with the English message as
//! the ID. The desktop equivalent is [`translate`](
//! key, fallback): `key` is the stable `msgctxt`, `fallback` is the current
//! English `msgid`. When the catalog has the key, the translation wins;
//! otherwise the English fallback renders.

#[cfg(test)]
use std::collections::HashMap;
use std::sync::OnceLock;

pub use dragent_i18n::{
    active_catalog_len, active_locale, catalog_snapshot, generation, intern_label, is_bundled_locale,
    is_pseudo_locale, load_catalog_json, main_instance, menu_text, pseudo_localize, t,
    translate, translate_fmt, translate_static, I18nInstance, DEFAULT_LOCALE, PSEUDO_LOCALES,
};

/// Canonical BCP-47 keys. Must match `SUPPORTED_LOCALES` in
/// `packages/i18n/locales.ts` (order-insensitive here).
pub const SUPPORTED_LOCALES: &[&str] = &[
    "en", "es", "fr", "de", "pt-BR", "ja", "ko", "zh-CN", "zh-TW", "ru", "tr",
];

/// Stored value meaning "follow the OS locale" (supported set `system` choice).
pub const SYSTEM_LOCALE_VALUE: &str = "system";

/// Own-language labels for the language switcher. Never translated — a lost
/// reader must still recognize theirs. No flags (contract §8).
pub const LOCALE_LABELS: &[(&str, &str)] = &[
    ("en", "English"),
    ("es", "Español"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("pt-BR", "Português (Brasil)"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh-CN", "中文（简体）"),
    ("zh-TW", "繁體中文（台灣）"),
    ("ru", "Русский"),
    ("tr", "Türkçe"),
];

/// Picker options: System (follow OS) + every shipped locale in its own
/// language. Stored values are canonical BCP-47 keys; `system`/empty means
/// "follow the OS locale".
pub const UI_LANGUAGE_OPTIONS: &[(&str, &str)] = &[
    ("System", "system"),
    ("English", "en"),
    ("Español", "es"),
    ("Français", "fr"),
    ("Deutsch", "de"),
    ("Português (Brasil)", "pt-BR"),
    ("日本語", "ja"),
    ("한국어", "ko"),
    ("中文（简体）", "zh-CN"),
    ("繁體中文（台灣）", "zh-TW"),
    ("Русский", "ru"),
    ("Türkçe", "tr"),
];

/// Alias kept for readability at call sites (same table as
/// [`UI_LANGUAGE_OPTIONS`]).
pub const UI_LANGUAGE_CHOICES: &[(&str, &str)] = UI_LANGUAGE_OPTIONS;

/// Non-canonical tags that resolve to a canonical key. Stored values and
/// catalog lookups never use these.
pub fn alias_for(tag: &str) -> Option<&'static str> {
    match tag.to_lowercase().replace('_', "-").as_str() {
        "pt" => Some("pt-BR"),
        "zh" => Some("zh-CN"),
        "zh-hans" | "zh-sg" => Some("zh-CN"),
        "zh-hant" | "zh-hk" | "zh-mo" => Some("zh-TW"),
        _ => None,
    }
}

pub fn is_supported(tag: &str) -> bool {
    SUPPORTED_LOCALES.contains(&tag)
}

/// Normalize one tag to a canonical locale. Script subtags never
/// prefix-match (`zh-Hant` is `zh-TW`, never `zh-CN`).
pub fn normalize_locale(tag: &str) -> Option<&str> {
    let cleaned = tag.trim().replace('_', "-");
    if cleaned.is_empty() {
        return None;
    }
    if let Some(hit) = SUPPORTED_LOCALES.iter().find(|l| **l == cleaned) {
        return Some(hit);
    }
    if let Some(aliased) = alias_for(&cleaned) {
        return Some(aliased);
    }
    let base = cleaned.split('-').next().unwrap_or("");
    SUPPORTED_LOCALES
        .iter()
        .find(|l| **l == base && !l.contains('-'))
        .copied()
}

/// Normalize a *stored* settings value to its canonical form for migration.
///
/// Legacy `pt`/`zh` short tags (written by older builds) map to `pt-BR` /
/// `zh-CN`. `""`/`system` stay as-is (follow OS); unknown tags return `None`
/// so callers fall back to English and re-persist the canonical key.
pub fn normalize_stored_locale(stored: &str) -> Option<&'static str> {
    let trimmed = stored.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(SYSTEM_LOCALE_VALUE) {
        return Some(SYSTEM_LOCALE_VALUE);
    }
    // Pseudo-locales are QA-only: accepted in-memory, never persisted.
    if is_pseudo_locale(trimmed) {
        return None;
    }
    // Case-insensitive exact match to a canonical key (`EN` → `en`).
    // `normalize_locale` borrows its input, so it cannot satisfy the
    // `'static` return here — match against the canonical table directly.
    if let Some(hit) = SUPPORTED_LOCALES
        .iter()
        .find(|l| l.eq_ignore_ascii_case(trimmed))
    {
        return Some(hit);
    }
    if let Some(aliased) = alias_for(trimmed) {
        return Some(aliased);
    }
    // Region/base fallback (`es-MX` → `es`; `zh-Hant` handled above).
    let canonical = resolve_locale(&[trimmed]);
    if canonical != DEFAULT_LOCALE {
        return Some(canonical);
    }
    if trimmed.eq_ignore_ascii_case(DEFAULT_LOCALE) {
        return Some(DEFAULT_LOCALE);
    }
    None
}

/// Resolve an ordered preference list (explicit choice first, OS locale
/// after) to one canonical locale. Unknown → `en`. Pseudo-locales never win
/// here (use [`resolve_locale_with_pseudo`] when QA explicitly requests one).
pub fn resolve_locale(preferred: &[&str]) -> &'static str {
    for tag in preferred {
        let trimmed = tag.trim();
        if trimmed.is_empty() || is_pseudo_locale(trimmed) {
            continue;
        }
        if let Some(matched) = normalize_locale(trimmed) {
            // `normalize_locale` only returns canonical keys or base locales,
            // both of which are in SUPPORTED_LOCALES or an alias target.
            if let Some(hit) = SUPPORTED_LOCALES.iter().find(|l| **l == matched) {
                return hit;
            }
        }
    }
    DEFAULT_LOCALE
}

/// Resolve with pseudo-locale support: returns `en-XA`/`en-XB` only when the
/// explicit choice (first preference) is one; every other path yields a
/// shippable locale. Mirrors `resolveLocaleWithPseudo` in `locales.ts`.
pub fn resolve_locale_with_pseudo(preferred: &[&str]) -> &'static str {
    if let Some(first) = preferred.first() {
        let trimmed = first.trim();
        if is_pseudo_locale(trimmed) {
            return PSEUDO_LOCALES
                .iter()
                .find(|l| **l == trimmed)
                .copied()
                .unwrap_or("en-XA");
        }
    }
    resolve_locale(preferred)
}

/// Recommended recognizer mapping for `voice::recognizer_locale` (adds
/// ru/tr/zh-TW; keeps existing arms). Pure function here so voice stays the
/// single behavior owner; `voice/mod.rs` mirrors it exactly (case- and
/// separator-insensitive, explicit regional tags preserved).
pub fn recognizer_locale(language: &str) -> &str {
    let normalized = language.trim().replace('_', "-");
    match normalized.to_lowercase().as_str() {
        "en" => "en-US",
        "de" => "de-DE",
        "fr" => "fr-FR",
        "es" => "es-ES",
        "it" => "it-IT",
        "nl" => "nl-NL",
        "pt" | "pt-br" => "pt-BR",
        "ja" => "ja-JP",
        "ko" => "ko-KR",
        "zh" | "zh-cn" | "zh-hans" | "zh-sg" => "zh-CN",
        "zh-tw" | "zh-hant" | "zh-hk" | "zh-mo" => "zh-TW",
        "ru" => "ru-RU",
        "tr" => "tr-TR",
        _ => language,
    }
}

// ── OS locale (existing system hooks) ─────────────────────────────────────
// macOS and Windows are asked for the language chosen in their settings. POSIX
// env (`LANG`, `LC_ALL`, `LC_MESSAGES`, `LANGUAGE`) follows, and is all Linux
// needs. On wasm the variables are simply absent → `en`.

/// Strip an OS locale tag to a BCP-47-ish candidate:
/// `de_DE.UTF-8@euro` → `de-DE`, `zh_Hant.HK` → `zh-Hant-HK`.
fn clean_os_tag(raw: &str) -> String {
    let mut tag = raw.trim().to_string();
    // `@modifier` / `.codeset` suffixes are never part of the locale match.
    if let Some(at) = tag.find('@') {
        tag.truncate(at);
    }
    if let Some(dot) = tag.find('.') {
        tag.truncate(dot);
    }
    tag = tag.replace('_', "-").trim().to_string();
    // `C`/`POSIX` mean "no locale" → drop.
    if tag.eq_ignore_ascii_case("C") || tag.eq_ignore_ascii_case("POSIX") {
        return String::new();
    }
    tag
}

/// OS locale preference list, highest priority first.
/// `LANGUAGE` (colon-separated, GNU convention) outranks `LC_ALL` >
/// `LC_MESSAGES` > `LANG`, mirroring gettext precedence.
///
/// The computer's own language setting comes first: an app opened from the
/// Finder, the Dock or the Start menu has none of these variables.
pub fn os_locale_tags() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    #[cfg(any(target_os = "macos", windows))]
    for tag in sys_locale::get_locales() {
        let cleaned = clean_os_tag(&tag);
        if !cleaned.is_empty() && !out.contains(&cleaned) {
            out.push(cleaned);
        }
    }
    let push_cleaned_list = |value: String, out: &mut Vec<String>| {
        for part in value.split(':') {
            let cleaned = clean_os_tag(part);
            if !cleaned.is_empty() && !out.iter().any(|e| e == &cleaned) {
                out.push(cleaned.clone());
            }
        }
    };
    if let Ok(language) = std::env::var("LANGUAGE") {
        push_cleaned_list(language, &mut out);
    }
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let cleaned = clean_os_tag(&value);
            if !cleaned.is_empty() && !out.iter().any(|e| e == &cleaned) {
                out.push(cleaned.clone());
            }
            // Only the first set LC_* wins below LANGUAGE (gettext rule).
            if !cleaned.is_empty() {
                break;
            }
        }
    }
    out
}

/// Resolve the full app locale: persisted `ui_language` setting first, then
/// OS locale tags, then `en` (contract §6).
///
/// `persisted`: the stored `ui_language` (`"system"`/`""` = follow OS).
/// `os_tags`: OS preference list (see [`os_locale_tags`]).
pub fn resolve_app_locale(persisted: Option<&str>, os_tags: &[&str]) -> &'static str {
    if let Some(stored) = persisted {
        let trimmed = stored.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(SYSTEM_LOCALE_VALUE) {
            // Explicit choice wins (pseudo-locales excluded — QA-only).
            if !is_pseudo_locale(trimmed) {
                if let Some(matched) = normalize_locale(trimmed) {
                    if let Some(hit) = SUPPORTED_LOCALES.iter().find(|l| **l == matched) {
                        return hit;
                    }
                }
                // Unknown explicit value: fall through to OS, not to another
                // visitor's language — then `en` (contract §6: never guess).
            }
        }
    }
    // OS locale second.
    let resolved = resolve_locale(os_tags);
    if resolved != DEFAULT_LOCALE {
        return resolved;
    }
    // Explicit-but-unknown persisted value with no OS match → `en`.
    // OS match already handled above; reaching here means English.
    DEFAULT_LOCALE
}

/// Convenience: resolve with the live OS environment.
/// `persisted_ui` is the stored `ui_language` value.
pub fn effective_locale(persisted_ui: &str) -> &'static str {
    let tags = os_locale_tags();
    let refs: Vec<&str> = tags.iter().map(String::as_str).collect();
    resolve_app_locale(Some(persisted_ui), &refs)
}

/// Embedded compiled catalogs (output of `scripts/i18n/compile.py`).
/// Catalogs are tiny in v1 (proof keys only) so every locale ships in the
/// binary — no fetch, no startup race. Revisit lazy disk loading when the
/// migrated string count grows.
fn embedded_catalog(locale: &str) -> Option<&'static str> {
    match locale {
        "es" => Some(include_str!(
            "../../../packages/i18n/locales/es/messages.json"
        )),
        "fr" => Some(include_str!(
            "../../../packages/i18n/locales/fr/messages.json"
        )),
        "de" => Some(include_str!(
            "../../../packages/i18n/locales/de/messages.json"
        )),
        "pt-BR" => Some(include_str!(
            "../../../packages/i18n/locales/pt-BR/messages.json"
        )),
        "ja" => Some(include_str!(
            "../../../packages/i18n/locales/ja/messages.json"
        )),
        "ko" => Some(include_str!(
            "../../../packages/i18n/locales/ko/messages.json"
        )),
        "zh-CN" => Some(include_str!(
            "../../../packages/i18n/locales/zh-CN/messages.json"
        )),
        "zh-TW" => Some(include_str!(
            "../../../packages/i18n/locales/zh-TW/messages.json"
        )),
        "ru" => Some(include_str!(
            "../../../packages/i18n/locales/ru/messages.json"
        )),
        "tr" => Some(include_str!(
            "../../../packages/i18n/locales/tr/messages.json"
        )),
        _ => None,
    }
}

/// Set the main UI language (main language setter pattern).
///
/// Normalizes `tag` (aliases included; `zh-Hant` → `zh-TW`), switches the
/// process-wide active locale, and clears the previous catalog so a stale
/// locale's strings can never leak into the new one. The caller persists the
/// canonical key to settings and lets every window + the native menu/tray
/// re-read on the next frame.
///
/// Pseudo-locales (`en-XA`/`en-XB`) are accepted in-memory for QA but must
/// never be persisted (see [`is_pseudo_locale`]).
/// Unknown tags resolve to `en` (logged once by the caller, never crash).
pub fn set_main_ui_language(tag: &str) -> &'static str {
    let trimmed = tag.trim();
    if is_pseudo_locale(trimmed) {
        dragent_i18n::set_locale(trimmed);
        return PSEUDO_LOCALES
            .iter()
            .find(|l| **l == trimmed)
            .copied()
            .unwrap_or("en-XA");
    }
    let canonical = resolve_locale(&[trimmed]);
    dragent_i18n::set_locale(canonical);
    // Load the embedded compiled catalog for the new locale. `en` renders
    // from fallback literals (bundled by design); a missing/unparseable JSON
    // leaves the catalog empty → English fallback, never blank.
    if canonical != DEFAULT_LOCALE && active_catalog_len() == 0 {
        if let Some(json) = embedded_catalog(canonical) {
            let _ = load_catalog_json(json, Some(canonical));
        }
    }
    canonical
}

/// Switch to a stored choice (`"system"` follows the computer's language).
/// The choice itself is not a language tag, so it is resolved here first.
pub fn apply_ui_language_choice(stored: &str) -> &'static str {
    set_main_ui_language(effective_locale(stored))
}

/// Serialize the global-mutating tests (the active locale/catalog is
/// process-wide; parallel tests would otherwise race each other).
#[cfg(test)]
pub fn test_lock() -> &'static std::sync::Mutex<()> {
    static TEST_LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    TEST_LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

/// Directly set the active locale for tests/tools (bypasses normalization).
#[allow(dead_code)]
pub fn set_active_locale_for_test(locale: &str) {
    dragent_i18n::set_locale_for_test(locale);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_change_changes_chat_and_settings_words() {
        let _guard = test_lock().lock().unwrap();
        set_main_ui_language("en");
        assert_eq!(
            translate("chat.welcome.title", "What should we work on?"),
            "What should we work on?"
        );
        set_main_ui_language("de");
        assert_eq!(
            translate("chat.welcome.title", "What should we work on?"),
            "Woran sollen wir arbeiten?"
        );
        assert_eq!(translate("settings.language.title", "Language"), "Sprache");
        set_main_ui_language("ja");
        assert_eq!(
            translate("chat.welcome.title", "What should we work on?"),
            "何に取り組みますか？"
        );
        set_main_ui_language("ru");
        assert_eq!(translate("settings.language.title", "Language"), "Язык");
        set_main_ui_language("en");
    }

    #[test]
    fn choosing_system_follows_the_computer_not_the_word_system() {
        let _guard = test_lock().lock().unwrap();
        apply_ui_language_choice("de");
        assert_eq!(active_locale(), "de");
        assert_eq!(translate("settings.language.title", "Language"), "Sprache");
        let applied = apply_ui_language_choice(SYSTEM_LOCALE_VALUE);
        assert_eq!(applied, effective_locale(SYSTEM_LOCALE_VALUE));
        assert_eq!(active_locale(), applied);
        set_main_ui_language("en");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_computers_language_is_known_without_a_terminal() {
        let own = sys_locale::get_locales().next().expect("a Mac has a language");
        assert_eq!(os_locale_tags().first(), Some(&clean_os_tag(&own)));
    }

    #[test]
    fn every_embedded_catalogue_parses_with_entries() {
        for locale in SUPPORTED_LOCALES.iter().filter(|l| **l != DEFAULT_LOCALE) {
            let json = embedded_catalog(locale).expect(locale);
            let parsed: HashMap<String, String> =
                serde_json::from_str(json).unwrap_or_else(|e| panic!("{locale}: {e}"));
            assert!(!parsed.is_empty(), "{locale} catalogue is empty");
            assert!(parsed.values().all(|v| !v.is_empty()), "{locale} has an empty entry");
        }
    }

    #[test]
    fn locale_list_matches_contract() {
        assert_eq!(SUPPORTED_LOCALES.len(), 11);
        assert!(SUPPORTED_LOCALES.contains(&"pt-BR"));
        assert!(SUPPORTED_LOCALES.contains(&"zh-CN"));
        assert!(SUPPORTED_LOCALES.contains(&"zh-TW"));
    }

    #[test]
    fn aliases_resolve_to_canonical_keys() {
        assert_eq!(normalize_locale("pt"), Some("pt-BR"));
        assert_eq!(normalize_locale("zh"), Some("zh-CN"));
        assert_eq!(normalize_locale("zh-Hant"), Some("zh-TW"));
        assert_eq!(normalize_locale("zh_HK"), Some("zh-TW"));
        assert_eq!(normalize_locale("es-MX"), Some("es"));
        assert_eq!(normalize_locale("xx"), None);
    }

    #[test]
    fn resolution_prefers_first_supported() {
        assert_eq!(resolve_locale(&["fr-CA", "es"]), "fr");
        assert_eq!(resolve_locale(&["xx", "ja"]), "ja");
        assert_eq!(resolve_locale(&[]), "en");
    }

    #[test]
    fn recognizer_map_covers_contract_locales() {
        assert_eq!(recognizer_locale("ru"), "ru-RU");
        assert_eq!(recognizer_locale("tr"), "tr-TR");
        assert_eq!(recognizer_locale("zh-Hant"), "zh-TW");
        assert_eq!(recognizer_locale("pt"), "pt-BR");
        // Existing arms unchanged.
        assert_eq!(recognizer_locale("ja"), "ja-JP");
        assert_eq!(recognizer_locale("it"), "it-IT");
    }

    #[test]
    fn proof_usages_fall_back_to_english() {
        let empty: HashMap<String, String> = HashMap::new();
        // Proof 1: settings title.
        assert_eq!(t(&empty, "settings.title", "Settings"), "Settings");
        // Proof 2: notification opt-in.
        assert_eq!(
            t(&empty, "notifications.enable", "Turn on notifications"),
            "Turn on notifications"
        );
        // Proof 3: translated entry wins when present.
        let mut catalog = HashMap::new();
        catalog.insert("settings.title".to_string(), "Ajustes".to_string());
        assert_eq!(t(&catalog, "settings.title", "Settings"), "Ajustes");
        assert_eq!(
            t(&catalog, "notifications.enable", "Turn on notifications"),
            "Turn on notifications"
        );
    }

    #[test]
    fn app_locale_prefers_persisted_then_os_then_en() {
        // Persisted choice wins over OS.
        assert_eq!(resolve_app_locale(Some("fr"), &["es", "de"]), "fr");
        // Legacy short tags migrate via aliases.
        assert_eq!(resolve_app_locale(Some("pt"), &["es"]), "pt-BR");
        assert_eq!(resolve_app_locale(Some("zh"), &["es"]), "zh-CN");
        // System/empty follows the OS list.
        assert_eq!(resolve_app_locale(Some("system"), &["ja"]), "ja");
        assert_eq!(resolve_app_locale(Some(""), &["de"]), "de");
        assert_eq!(resolve_app_locale(None, &["ru"]), "ru");
        // Unknown persisted value never guesses: OS first, then English.
        assert_eq!(resolve_app_locale(Some("xx"), &["es"]), "es");
        assert_eq!(resolve_app_locale(Some("xx"), &["xx"]), "en");
        assert_eq!(resolve_app_locale(None, &[]), "en");
        // Script-subtag mapping is explicit: zh-Hant → zh-TW, never zh-CN.
        assert_eq!(resolve_app_locale(None, &["zh-Hant"]), "zh-TW");
        assert_eq!(resolve_app_locale(Some("system"), &["zh-HK"]), "zh-TW");
    }

    #[test]
    fn translate_falls_back_and_prefers_catalog() {
        let _guard = test_lock().lock().unwrap();
        set_active_locale_for_test("en");
        assert_eq!(translate("settings.title", "Settings"), "Settings");
        let json = r#"{"settings.title": "Ajustes"}"#;
        set_main_ui_language("es");
        assert_eq!(load_catalog_json(json, Some("es")).unwrap(), 1);
        assert_eq!(translate("settings.title", "Settings"), "Ajustes");
        // Missing entry falls back to English.
        assert_eq!(
            translate("notifications.enable", "Turn on notifications"),
            "Turn on notifications"
        );
        // Empty msgstr falls back too (sparse target / pre-init guard).
        let json_empty = r#"{"settings.title": ""}"#;
        assert_eq!(load_catalog_json(json_empty, Some("es")).unwrap(), 0);
        assert_eq!(translate("settings.title", "Settings"), "Settings");
        // Stale fetch never overwrites a newer activation (race guard).
        // NOTE: set_main_ui_language now auto-loads the embedded catalog, so
        // the formerly-empty fr catalog contains translations — assert the
        // guard with a key no catalog ships, not with settings.title.
        set_main_ui_language("fr");
        assert_eq!(load_catalog_json(json, Some("es")).unwrap(), 0);
        assert_eq!(
            translate("test.stale-guard-key", "Guard fallback"),
            "Guard fallback"
        );
        set_active_locale_for_test("en");
    }

    #[test]
    fn menu_text_never_renders_empty() {
        let _guard = test_lock().lock().unwrap();
        set_active_locale_for_test("en");
        assert_eq!(menu_text("app.menu.new-window", "New Window"), "New Window");
        // Empty fallback degrades to the stable ID, never blank.
        assert_eq!(menu_text("app.menu.new-window", ""), "app.menu.new-window");
        set_active_locale_for_test("en");
    }

    #[test]
    fn pseudo_locales_expand_and_reverse() {
        let _guard = test_lock().lock().unwrap();
        let expanded = pseudo_localize("Settings", "en-XA");
        assert!(expanded.starts_with("⟦"));
        assert!(expanded.ends_with("⟧"));
        assert!(expanded.len() > "Settings".len());
        // Accent map applied (a→å, e→ë, i→ï, o→ö).
        assert!(expanded.contains('ë') || expanded.contains("Së"));
        let bidi = pseudo_localize("abc", "en-XB");
        assert_eq!(bidi, "⟦\u{202e}cba\u{202c}⟧");
        // Active pseudo locale transforms the fallback at translate time.
        set_active_locale_for_test("en-XA");
        let out = translate("settings.title", "Settings");
        assert!(out.starts_with("⟦"));
        assert_ne!(out, "Settings");
        set_active_locale_for_test("en");
        // Pseudo never wins implicit resolution, only explicit first choice.
        assert_eq!(resolve_locale(&["en-XA", "fr"]), "fr");
        assert_eq!(resolve_locale_with_pseudo(&["en-XA", "fr"]), "en-XA");
        assert_eq!(resolve_locale_with_pseudo(&["fr", "en-XA"]), "fr");
    }

    #[test]
    fn os_tag_cleaning_strips_codeset_and_modifier() {
        assert_eq!(clean_os_tag("de_DE.UTF-8"), "de-DE");
        // "HK" sits in the codeset slot (language[_territory][.codeset][@modifier]),
        // so it is stripped like "UTF-8"; the script subtag alone still
        // resolves via the zh-Hant → zh-TW alias in normalize_locale().
        assert_eq!(clean_os_tag("zh_Hant.HK"), "zh-Hant");
        assert_eq!(clean_os_tag("fr_FR@euro"), "fr-FR");
        assert_eq!(clean_os_tag("C"), "");
        assert_eq!(clean_os_tag("POSIX"), "");
    }

    #[test]
    fn stored_locale_migration_keeps_canonical_keys() {
        assert_eq!(normalize_stored_locale("pt"), Some("pt-BR"));
        assert_eq!(normalize_stored_locale("zh"), Some("zh-CN"));
        assert_eq!(normalize_stored_locale("zh-Hant"), Some("zh-TW"));
        assert_eq!(normalize_stored_locale("system"), Some("system"));
        assert_eq!(normalize_stored_locale(""), Some("system"));
        assert_eq!(normalize_stored_locale("fr"), Some("fr"));
        assert_eq!(normalize_stored_locale("en-XA"), None);
        assert_eq!(normalize_stored_locale("xx"), None);
    }

    #[test]
    fn scoped_instance_mirrors_main_fallback_rules() {
        let mut catalog = HashMap::new();
        catalog.insert("voice.mic.connecting".to_string(), "Connexion…".to_string());
        let inst = I18nInstance::with_catalog("fr", catalog);
        assert_eq!(inst.t("voice.mic.connecting", "Connecting…"), "Connexion…");
        assert_eq!(inst.t("voice.mic.recording", "Recording…"), "Recording…");
    }
}
