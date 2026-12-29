//! Font resolution shared by app text, editors, and terminals.
//!
//! Inter, Fira Code, and JetBrains Mono are bundled for every platform. Apple
//! system fonts are resolved through Core Text and never copied into the bundle.

use std::sync::OnceLock;

use warpui_core::fonts::{roles, Cache as FontCache, FamilyId};

use crate::console::editor_settings::EditorSettings;

#[cfg(target_os = "macos")]
pub const DEFAULT_TERMINAL_FONT_LABEL: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_TERMINAL_FONT_LABEL: &str = "Fira Code";

/// The interface font when none is chosen: the system font on macOS (as
/// native apps draw), bundled Inter elsewhere.
#[cfg(target_os = "macos")]
pub const DEFAULT_UI_FONT_LABEL: &str = SYSTEM_UI_FONT_LABEL;
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_UI_FONT_LABEL: &str = "Inter";

/// The macOS system font, offered as an interface font choice.
#[cfg(target_os = "macos")]
pub const SYSTEM_UI_FONT_LABEL: &str = "SF Pro";

/// The font roles every view keeps: interface, prompt, code, terminal and
/// the conversation in an agent chat. The families and weight behind them follow Settings →
/// Appearance → Typography, so a change reaches all text at once (see
/// [`apply_typography`]).
#[derive(Clone, Copy)]
struct Roles {
    ui: FamilyId,
    prompt: FamilyId,
    code: FamilyId,
    terminal: FamilyId,
    chat: FamilyId,
}

static ROLES: OnceLock<Roles> = OnceLock::new();

fn roles(cache: &mut FontCache) -> Roles {
    if let Some(roles) = ROLES.get() {
        return *roles;
    }
    let fresh = Roles {
        ui: roles::create(FamilyId(0)),
        prompt: roles::create(FamilyId(0)),
        code: roles::create(FamilyId(0)),
        terminal: roles::create(FamilyId(0)),
        chat: roles::create(FamilyId(0)),
    };
    let roles = *ROLES.get_or_init(|| fresh);
    apply_typography(cache);
    roles
}

/// The font for all interface text.
pub fn ui_family(cache: &mut FontCache) -> FamilyId {
    roles(cache).ui
}

/// Use the current interface role in render helpers without a font-cache borrow.
pub fn ui_role(fallback: FamilyId) -> FamilyId {
    ROLES.get().map(|roles| roles.ui).unwrap_or(fallback)
}

/// The font for the boxes people write prompts in.
pub fn prompt_family(cache: &mut FontCache) -> FamilyId {
    roles(cache).prompt
}

/// The prompt role without a font-cache borrow.
pub fn prompt_role(fallback: FamilyId) -> FamilyId {
    ROLES.get().map(|roles| roles.prompt).unwrap_or(fallback)
}

/// The font of the conversation in an agent chat, without a font-cache
/// borrow.
pub fn chat_role(fallback: FamilyId) -> FamilyId {
    ROLES.get().map(|roles| roles.chat).unwrap_or(fallback)
}

/// The font for code: editors, diffs, code blocks, paths and commands.
pub fn code_family(cache: &mut FontCache) -> FamilyId {
    roles(cache).code
}

/// The code role without a font-cache borrow.
pub fn code_role(fallback: FamilyId) -> FamilyId {
    ROLES.get().map(|roles| roles.code).unwrap_or(fallback)
}

/// The font for terminal output and the shell's command line.
pub fn terminal_family(cache: &mut FontCache) -> FamilyId {
    roles(cache).terminal
}

/// The terminal role without a font-cache borrow.
pub fn terminal_role(fallback: FamilyId) -> FamilyId {
    ROLES.get().map(|roles| roles.terminal).unwrap_or(fallback)
}

/// Point every role at the families in the saved settings. The weight
/// setting moves monospace text only: interface headings and body keep the
/// weights they were designed with. Returns whether any text now draws
/// differently; callers then repaint.
pub fn apply_typography(cache: &mut FontCache) -> bool {
    let roles = roles(cache);
    let settings = EditorSettings::global();
    let mono_shift = roles::shift_for(settings.editor.font_weight);
    let ui = interface_family(cache, settings.interface_family());
    let prompt = interface_family(cache, settings.prompt_family());
    let chat = interface_family(cache, settings.chat_family());
    let code = mono_family(cache, settings.code_family());
    let terminal = mono_family(cache, settings.terminal_family());
    let mut changed = roles::retarget(roles.ui, ui, 0);
    changed |= roles::retarget(roles.prompt, prompt, 0);
    changed |= roles::retarget(roles.chat, chat, 0);
    changed |= roles::retarget(roles.code, code, mono_shift);
    changed |= roles::retarget(roles.terminal, terminal, mono_shift);
    changed
}

/// The source editor's family name (code font).
pub fn editor_family_name() -> Option<String> {
    EditorSettings::global().code_family().map(str::to_string)
}

/// Resolve an interface family by name; `None` is the platform default
/// (the system font on macOS, bundled Inter elsewhere). Any family can
/// draw interface text, monospace ones included.
fn interface_family(cache: &mut FontCache, preferred: Option<&str>) -> FamilyId {
    #[cfg(target_os = "macos")]
    let preferred = preferred.or(Some(SYSTEM_UI_FONT_LABEL));
    if let Some(family) = preferred.filter(|family| !family.eq_ignore_ascii_case("Inter")) {
        #[cfg(target_os = "macos")]
        let loaded = if family.eq_ignore_ascii_case(SYSTEM_UI_FONT_LABEL) {
            cache.load_system_font("SF Pro Text")
        } else {
            concrete_family(cache, family)
        };
        #[cfg(not(target_os = "macos"))]
        let loaded = concrete_family(cache, family);
        if let Ok(id) = loaded {
            return id;
        }
        log::warn!("[fonts] interface font '{family}' unavailable; using Inter");
    }
    bundled_inter(cache)
        .or_else(|_| cache.load_system_font("Inter"))
        .or_else(|_| cache.load_system_font("Segoe UI"))
        .or_else(|_| cache.load_system_font("Arial"))
        .unwrap_or_else(|_| mono_family(cache, None))
}

/// A family by name: the bundled monospace families, else an installed one.
fn concrete_family(cache: &mut FontCache, family: &str) -> anyhow::Result<FamilyId> {
    if family.eq_ignore_ascii_case("Fira Code") {
        bundled_family(cache)
    } else if family.eq_ignore_ascii_case("JetBrains Mono") {
        bundled_jetbrains_mono(cache)
    } else {
        cache.load_system_font(family)
    }
}

/// Bundled Inter 4.1 from the official release, under SIL OFL 1.1.
pub fn bundled_inter(cache: &mut FontCache) -> anyhow::Result<FamilyId> {
    cache.load_family_from_bytes(
        "Inter",
        vec![
            include_bytes!("../assets/fonts/Inter-Light.ttf").to_vec(),
            include_bytes!("../assets/fonts/Inter-Regular.ttf").to_vec(),
            include_bytes!("../assets/fonts/Inter-Medium.ttf").to_vec(),
            include_bytes!("../assets/fonts/Inter-SemiBold.ttf").to_vec(),
            include_bytes!("../assets/fonts/Inter-Bold.ttf").to_vec(),
            include_bytes!("../assets/fonts/Inter-Italic.ttf").to_vec(),
            include_bytes!("../assets/fonts/Inter-BoldItalic.ttf").to_vec(),
        ],
    )
}

/// Load the bundled Fira Code family (Regular/Bold/Medium/Light) into `cache`.
pub fn bundled_family(cache: &mut FontCache) -> anyhow::Result<FamilyId> {
    cache.load_family_from_bytes(
        "Fira Code",
        vec![
            include_bytes!("../assets/fonts/FiraCode-Regular.ttf").to_vec(),
            include_bytes!("../assets/fonts/FiraCode-Bold.ttf").to_vec(),
            include_bytes!("../assets/fonts/FiraCode-Medium.ttf").to_vec(),
            include_bytes!("../assets/fonts/FiraCode-Light.ttf").to_vec(),
        ],
    )
}

/// A second bundled monospace family, available even without system fonts.
pub fn bundled_jetbrains_mono(cache: &mut FontCache) -> anyhow::Result<FamilyId> {
    cache.load_family_from_bytes(
        "JetBrains Mono",
        vec![
            include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf").to_vec(),
            include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf").to_vec(),
        ],
    )
}

/// Resolve a monospace family by name. Menlo is the macOS default.
fn mono_family(cache: &mut FontCache, preferred: Option<&str>) -> FamilyId {
    if let Some(family) = preferred {
        if let Ok(id) = concrete_family(cache, family) {
            return id;
        }
        log::warn!(
            "[fonts] preferred font '{family}' unavailable; using {}",
            DEFAULT_TERMINAL_FONT_LABEL
        );
    }
    #[cfg(target_os = "macos")]
    if let Ok(id) = cache.load_system_font("Menlo") {
        return id;
    }
    bundled_family(cache)
        .or_else(|_| cache.load_system_font("Consolas"))
        .unwrap_or(FamilyId(0))
}
