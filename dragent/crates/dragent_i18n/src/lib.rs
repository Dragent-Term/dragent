//! Runtime UI language lookup shared by the desktop app and the viewer.
//!
//! The active locale and its compiled catalogue live here so every layer that
//! draws words reads the same language. The app owns locale negotiation and
//! catalogue loading (`dragent::i18n` re-exports this module's lookups); this
//! crate only holds the process-wide state and the `translate` lookups.
//!
//! It compiles for the web build: no file access and nothing spawned. `en` is bundled
//! by construction: the English fallback literals in code ARE its catalogue, so
//! a missing or empty entry always renders the fallback.
//!
//! The `test-isolation` feature (enabled by the app's test build) keeps the
//! active language per thread instead, so one test switching language cannot
//! change the words another test reads.

use std::collections::HashMap;

mod origin;

pub use origin::{origin_of, Origin};

/// Source language and universal fallback.
pub const DEFAULT_LOCALE: &str = "en";

/// QA-only runtime transforms, never shipped locales.
pub const PSEUDO_LOCALES: &[&str] = &["en-XA", "en-XB"];

pub fn is_pseudo_locale(tag: &str) -> bool {
    PSEUDO_LOCALES.contains(&tag)
}

struct ActiveState {
    locale: String,
    catalog: HashMap<String, String>,
    /// Bumped whenever the locale or catalog changes, so cached static
    /// labels never outlive the words they were made from.
    generation: u64,
}

impl Default for ActiveState {
    fn default() -> Self {
        Self {
            locale: DEFAULT_LOCALE.to_string(),
            catalog: HashMap::new(),
            generation: 0,
        }
    }
}

fn bump(state: &mut ActiveState) {
    state.generation = state.generation.wrapping_add(1);
}

/// The one process-wide state. Reads and writes must both come through here:
/// a `static` declared inside each of them would be two separate states, and a
/// language change would never reach the words on screen.
#[cfg(not(feature = "test-isolation"))]
fn shared_state() -> &'static std::sync::RwLock<ActiveState> {
    use std::sync::{OnceLock, RwLock};
    static ACTIVE: OnceLock<RwLock<ActiveState>> = OnceLock::new();
    ACTIVE.get_or_init(|| RwLock::new(ActiveState::default()))
}

#[cfg(not(feature = "test-isolation"))]
fn read_state<R>(f: impl FnOnce(&ActiveState) -> R) -> R {
    f(&shared_state()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner))
}

#[cfg(not(feature = "test-isolation"))]
fn write_state<R>(f: impl FnOnce(&mut ActiveState) -> R) -> R {
    f(&mut shared_state()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner))
}

#[cfg(feature = "test-isolation")]
thread_local! {
    static ACTIVE: std::cell::RefCell<ActiveState> =
        std::cell::RefCell::new(ActiveState::default());
}

#[cfg(feature = "test-isolation")]
fn read_state<R>(f: impl FnOnce(&ActiveState) -> R) -> R {
    ACTIVE.with(|state| f(&state.borrow()))
}

#[cfg(feature = "test-isolation")]
fn write_state<R>(f: impl FnOnce(&mut ActiveState) -> R) -> R {
    ACTIVE.with(|state| f(&mut state.borrow_mut()))
}

/// Current main-instance locale (BCP-47 canonical key or `en-XA`/`en-XB`).
pub fn active_locale() -> String {
    read_state(|s| s.locale.clone())
}

/// Number of translated entries loaded for the active locale.
pub fn active_catalog_len() -> usize {
    read_state(|s| s.catalog.len())
}

/// `true` for the bundled locale (`en` needs no fetch).
pub fn is_bundled_locale(locale: &str) -> bool {
    locale == DEFAULT_LOCALE
}

/// Switch the active locale, dropping the previous catalogue when it changes
/// so a stale locale's strings can never leak into the new one.
pub fn set_locale(locale: &str) {
    write_state(|state| {
        if state.locale != locale {
            state.locale = locale.to_string();
            state.catalog.clear();
        }
        bump(state);
    })
}

/// Set the active locale for tests/tools (bypasses normalization, always
/// clears the catalogue).
pub fn set_locale_for_test(locale: &str) {
    write_state(|state| {
        state.locale = locale.to_string();
        state.catalog.clear();
        bump(state);
    })
}

/// Replace the active locale's catalogue.
pub fn set_catalog(catalog: HashMap<String, String>) {
    write_state(|state| {
        state.catalog = catalog;
        bump(state);
    })
}

/// Fill the catalogue only when it is empty (embedded catalogue load).
pub fn fill_catalog_if_empty(catalog: HashMap<String, String>) {
    write_state(|state| {
        if state.catalog.is_empty() {
            state.catalog = catalog;
            bump(state);
        }
    })
}

/// Snapshot of the active locale and its catalogue.
pub fn catalog_snapshot() -> (String, HashMap<String, String>) {
    read_state(|s| (s.locale.clone(), s.catalog.clone()))
}

/// Load a compiled catalog (`messages.json` content: `{"msgctxt": "msgstr"}`)
/// into the active locale. Returns the entry count. Empty `msgstr` values are
/// dropped (sparse targets fall back to English by design).
///
/// Pass `None` as `for_locale` to load for the current active locale, or
/// `Some(locale)` to guard against a stale fetch overwriting a newer
/// activation: a mismatch is ignored and reported as `Ok(0)`.
pub fn load_catalog_json(json: &str, for_locale: Option<&str>) -> Result<usize, String> {
    let parsed: HashMap<String, String> =
        serde_json::from_str(json).map_err(|e| format!("invalid catalog JSON: {e}"))?;
    write_state(|state| {
        if let Some(expected) = for_locale {
            if state.locale != expected {
                // Stale request loses (race guard).
                return Ok(0);
            }
        }
        state.catalog.clear();
        bump(state);
        let mut count = 0;
        for (k, v) in parsed {
            if v.is_empty() {
                continue;
            }
            state.catalog.insert(k, v);
            count += 1;
        }
        Ok(count)
    })
}

/// Catalog lookup by stable msgctxt with English fallback.
pub fn t<'a>(catalog: &'a HashMap<String, String>, id: &str, fallback: &'a str) -> &'a str {
    match catalog.get(id).map(String::as_str) {
        Some(s) if !s.is_empty() => s,
        _ => fallback,
    }
}

/// Look up `key` in the active catalog, falling back to English `fallback`.
pub fn translate(key: &str, fallback: &str) -> String {
    let text = lookup(key, fallback);
    origin::remember(key, fallback, &[], &text);
    text
}

fn lookup(key: &str, fallback: &str) -> String {
    read_state(|state| {
        if is_pseudo_locale(&state.locale) {
            return pseudo_localize(fallback, &state.locale);
        }
        match state.catalog.get(key).map(String::as_str) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => fallback.to_string(),
        }
    })
}

/// [`translate`] with `{name}` placeholder substitution.
pub fn translate_fmt(key: &str, fallback: &str, vars: &[(&str, &str)]) -> String {
    let text = filled(lookup(key, fallback), vars);
    origin::remember(key, fallback, vars, &text);
    text
}

fn filled(mut text: String, vars: &[(&str, &str)]) -> String {
    for (name, value) in vars {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// Changes whenever words may read differently: another language, or more of
/// its words.
pub fn generation() -> u64 {
    read_state(|s| s.generation)
}

/// [`translate`] whose result lives for the rest of the run, for labels kept
/// in `&'static str` fields. Each generation and key is interned once, not
/// once per drawn frame. Under `test-isolation` the cache is per thread, so
/// parallel tests switching language never share another thread's words.
pub fn translate_static(key: &str, fallback: &str) -> &'static str {
    let gen = generation();
    if let Some(label) = static_cached(gen, key) {
        origin::remember(key, fallback, &[], label);
        return label;
    }
    let label: &'static str = Box::leak(translate(key, fallback).into_boxed_str());
    static_store(gen, key, label);
    label
}

/// Keeps `text` for the rest of the run and returns it. Display code with a
/// `&'static str` field wraps its translation in this; each distinct text is
/// kept once, so drawing every frame does not grow it.
pub fn intern_label(text: String) -> &'static str {
    use std::sync::{OnceLock, RwLock};
    static LABELS: OnceLock<RwLock<HashMap<String, &'static str>>> = OnceLock::new();
    let labels = LABELS.get_or_init(|| RwLock::new(HashMap::new()));
    if let Some(label) = labels
        .read()
        .ok()
        .and_then(|cache| cache.get(text.as_str()).copied())
    {
        return label;
    }
    let label: &'static str = Box::leak(text.clone().into_boxed_str());
    if let Ok(mut cache) = labels.write() {
        cache.entry(text).or_insert(label);
    }
    label
}

/// Interned labels by generation, shared by the lookup and the store below.
#[cfg(not(feature = "test-isolation"))]
type StaticLabels = std::sync::RwLock<HashMap<u64, HashMap<String, &'static str>>>;

#[cfg(not(feature = "test-isolation"))]
fn static_labels() -> &'static StaticLabels {
    static CACHE: std::sync::OnceLock<StaticLabels> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

#[cfg(not(feature = "test-isolation"))]
fn static_cached(gen: u64, key: &str) -> Option<&'static str> {
    static_labels()
        .read()
        .ok()
        .and_then(|c| c.get(&gen).and_then(|w| w.get(key)).copied())
}

#[cfg(not(feature = "test-isolation"))]
fn static_store(gen: u64, key: &str, label: &'static str) {
    if let Ok(mut c) = static_labels().write() {
        c.entry(gen).or_default().insert(key.to_string(), label);
    }
}

#[cfg(feature = "test-isolation")]
thread_local! {
    static STATIC_CACHE: std::cell::RefCell<HashMap<u64, HashMap<String, &'static str>>> =
        std::cell::RefCell::new(HashMap::new());
}

#[cfg(feature = "test-isolation")]
fn static_cached(gen: u64, key: &str) -> Option<&'static str> {
    STATIC_CACHE.with(|c| {
        c.borrow()
            .get(&gen)
            .and_then(|w| w.get(key))
            .copied()
    })
}

#[cfg(feature = "test-isolation")]
fn static_store(gen: u64, key: &str, label: &'static str) {
    STATIC_CACHE.with(|c| {
        c.borrow_mut()
            .entry(gen)
            .or_default()
            .insert(key.to_string(), label);
    });
}

/// A scoped i18n instance: one locale + its catalog + English. Most code
/// uses the process-wide lookup ([`translate`]); reach for this in tests or
/// isolated surfaces that must not disturb the active language.
#[derive(Debug, Clone, Default)]
pub struct I18nInstance {
    pub locale: String,
    pub catalog: HashMap<String, String>,
    pub english: HashMap<String, String>,
}

impl I18nInstance {
    pub fn english() -> Self {
        Self {
            locale: DEFAULT_LOCALE.to_string(),
            catalog: HashMap::new(),
            english: HashMap::new(),
        }
    }

    pub fn with_catalog(locale: &str, catalog: HashMap<String, String>) -> Self {
        Self {
            locale: locale.to_string(),
            catalog,
            english: HashMap::new(),
        }
    }

    pub fn t(&self, id: &str, fallback: &str) -> String {
        if is_pseudo_locale(&self.locale) {
            return pseudo_localize(fallback, &self.locale);
        }
        match self.catalog.get(id).map(String::as_str) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => match self.english.get(id).map(String::as_str) {
                Some(s) if !s.is_empty() => s.to_string(),
                _ => fallback.to_string(),
            },
        }
    }
}

/// Snapshot of the current active instance (locale + catalog clone).
pub fn main_instance() -> I18nInstance {
    let (locale, catalog) = catalog_snapshot();
    I18nInstance {
        locale,
        catalog,
        english: HashMap::new(),
    }
}

/// Native menu/tray text: same as [`translate`] but guaranteed non-empty.
pub fn menu_text(key: &str, fallback: &str) -> String {
    let text = translate(key, fallback);
    if text.is_empty() {
        key.to_string()
    } else {
        text
    }
}

// ── Pseudo-localization (QA-only) ─────────────────────────────────────────

const ACCENTED: &[(&str, &str)] = &[
    ("a", "å"), ("A", "Å"), ("e", "ë"), ("E", "Ë"), ("i", "ï"), ("I", "Ï"),
    ("o", "ö"), ("O", "Ö"), ("u", "ü"), ("U", "Ü"), ("y", "ÿ"), ("Y", "Ÿ"),
    ("c", "ç"), ("C", "Ç"), ("n", "ñ"), ("N", "Ñ"), ("d", "ð"), ("D", "Ð"),
];

fn accent_char(ch: char) -> char {
    for (plain, accented) in ACCENTED {
        if plain.chars().next() == Some(ch) {
            return accented.chars().next().unwrap_or(ch);
        }
    }
    ch
}

/// QA-only pseudo-localization transform. `en-XA`: accent-map vowels + wrap
/// in `⟦…⟧` + ~40% length padding. `en-XB`: reversed with bidi marks.
pub fn pseudo_localize(text: &str, which: &str) -> String {
    if which == "en-XB" {
        let reversed: String = text.chars().rev().collect();
        return format!("⟦\u{202e}{reversed}\u{202c}⟧");
    }
    let accented: String = text.chars().map(accent_char).collect();
    let pad_len = ((text.chars().count() as f32) * 0.4).ceil() as usize;
    let pad: String = std::iter::repeat('~').take(pad_len).collect();
    format!("⟦{accented}{pad}⟧")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        use std::sync::OnceLock;
        static L: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        L.get_or_init(|| std::sync::Mutex::new(())).lock().unwrap()
    }

    #[test]
    fn lookup_prefers_catalog_then_english() {
        let _g = lock();
        set_locale_for_test("en");
        assert_eq!(translate("k", "Fallback"), "Fallback");
        let mut c = HashMap::new();
        c.insert("k".to_string(), "Wert".to_string());
        set_catalog(c);
        assert_eq!(translate("k", "Fallback"), "Wert");
        assert_eq!(translate("other", "Fallback"), "Fallback");
    }

    #[test]
    fn format_substitutes_named_parts() {
        let _g = lock();
        set_locale_for_test("en");
        assert_eq!(translate_fmt("k", "{n} files", &[("n", "3")]), "3 files");
    }

    /// Run without `test-isolation` (`cargo test -p dragent_i18n`), this goes
    /// through the state the shipped app uses.
    #[test]
    fn a_language_change_reaches_every_lookup() {
        let _g = lock();
        // Another test may have left its words.
        set_catalog(HashMap::new());
        set_locale("en");
        assert_eq!(translate_static("k", "Settings"), "Settings");

        set_locale("de");
        load_catalog_json(r#"{"k":"Einstellungen"}"#, Some("de")).unwrap();
        assert_eq!(active_locale(), "de");
        assert_eq!(active_catalog_len(), 1);
        assert_eq!(translate("k", "Settings"), "Einstellungen");
        let label = translate_static("k", "Settings");
        assert_eq!(label, "Einstellungen");
        assert!(
            std::ptr::eq(label, translate_static("k", "Settings")),
            "a label is kept once, not once per drawn frame"
        );

        set_locale("en");
        assert_eq!(translate("k", "Settings"), "Settings");
        assert_eq!(translate_static("k", "Settings"), "Settings");
    }

    #[test]
    fn a_kept_text_follows_the_language_both_ways() {
        let _g = lock();
        let german = || {
            set_locale("de");
            let json = r#"{"hint":"Suchen…","inner":"Suche","ask":"Frag {who}"}"#;
            load_catalog_json(json, Some("de")).unwrap();
        };
        german();
        // Received in German, by each way of looking a text up.
        let plain = origin_of(&translate("hint", "Search…")).unwrap();
        let named = origin_of(&translate_fmt("ask", "Ask {who}", &[("who", "Ada")])).unwrap();
        let nested = origin_of(&translate("hint", &translate("inner", "Find"))).unwrap();
        translate_static("hint", "Search…");
        let cached = origin_of(translate_static("hint", "Search…")).unwrap();
        let texts = || [&plain, &named, &nested, &cached].map(Origin::text);
        assert_eq!(texts(), ["Suchen…", "Frag Ada", "Suchen…", "Suchen…"]);
        set_locale("en");
        assert_eq!(texts(), ["Search…", "Ask Ada", "Find", "Search…"]);
        german();
        assert_eq!(texts(), ["Suchen…", "Frag Ada", "Suchen…", "Suchen…"]);
        set_locale("en");
    }

    #[test]
    fn words_that_were_never_translated_have_no_origin() {
        let _g = lock();
        translate("k", "Search…");
        assert_eq!(origin_of("~/projects/my-app"), None);
        assert_eq!(origin_of(""), None);
        // Long enough ago is forgotten.
        for n in 0..100 {
            translate("other", &format!("text {n}"));
        }
        assert_eq!(origin_of("Search…"), None);
        assert!(origin_of("text 99").is_some() && origin_of("text 70").is_some());
    }
}
