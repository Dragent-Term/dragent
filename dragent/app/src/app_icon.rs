//! The user's chosen app (Dock) icon: which bundled PNG the running app
//! presents on macOS, independent of the light/dark theme. Persisted on
//! [`crate::setup::UiSettings`]; applied at startup and whenever the
//! choice changes (Settings → Appearance, or `dragent settings app-icon`).

use serde::{Deserialize, Serialize};

/// Which bundled icon the app shows in the Dock while it runs.
///
/// Settings saved by the first version of this picker used `silver` (now
/// Snow, the light 3D tile) and `3d` (now Default): both still load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppIconStyle {
    /// The raised, bevelled dark tile with the silver mark casting a
    /// shadow: the app's own icon.
    #[default]
    #[serde(alias = "3d")]
    Default,
    /// The same raised tile in snow white, graphite mark.
    #[serde(alias = "silver")]
    Snow,
    /// The original flat dark tile.
    Classic,
}

impl AppIconStyle {
    /// Every choice, in picker order.
    pub const ALL: [AppIconStyle; 3] = [Self::Default, Self::Snow, Self::Classic];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Snow => "Snow",
            Self::Classic => "Classic",
        }
    }

    /// The value `dragent settings app-icon` shows and accepts.
    pub fn as_cli(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Snow => "snow",
            Self::Classic => "classic",
        }
    }

    /// Parses a CLI value (`default`, `snow` or `classic`, any case; the
    /// earlier `3d` and `silver` still work).
    pub fn parse_cli(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "default" | "3d" => Some(Self::Default),
            "snow" | "silver" => Some(Self::Snow),
            "classic" => Some(Self::Classic),
            _ => None,
        }
    }

    /// Bundled-asset path of this style's PNG (see `DragentAssets`).
    pub fn asset_path(self) -> &'static str {
        match self {
            Self::Default => "icons/dragent-icon.png",
            Self::Snow => "icons/dragent-icon-snow.png",
            Self::Classic => "icons/dragent-icon-classic.png",
        }
    }

    /// The embedded PNG bytes for this style. Pure mapping, so it is
    /// testable without AppKit or a running app.
    pub fn png_bytes(self) -> &'static [u8] {
        match self {
            Self::Default => include_bytes!("../assets/dragent/icons/dragent-icon.png"),
            Self::Snow => include_bytes!("../assets/dragent/icons/dragent-icon-snow.png"),
            Self::Classic => include_bytes!("../assets/dragent/icons/dragent-icon-classic.png"),
        }
    }
}

/// Point the macOS Dock / Cmd-Tab icon at the chosen style's PNG. A quick
/// main-thread AppKit call over the embedded bytes (no file IO); the
/// bundled `.icns` is untouched, so this only affects the running app.
/// Windows/Linux have no window-icon setter in warpui, so there the
/// bundled icon is used as-is.
///
/// Called on the UI thread at startup (window creation) and whenever the
/// choice changes in Settings — never on a theme change.
#[cfg(all(target_os = "macos", not(target_family = "wasm")))]
pub fn apply_app_icon(style: AppIconStyle) {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    let bytes = style.png_bytes();

    // SAFETY: plain AppKit calls on the main thread. `sharedApplication`
    // is the process singleton; the image is built from the embedded PNG
    // and handed to it — nothing is retained past the call.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let data: *mut AnyObject = msg_send![
            class!(NSData),
            dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(),
            length: bytes.len()
        ];
        if data.is_null() {
            return;
        }
        let image: *mut AnyObject = msg_send![class!(NSImage), alloc];
        if image.is_null() {
            return;
        }
        let image: *mut AnyObject = msg_send![image, initWithData: data];
        if image.is_null() {
            return;
        }
        let _: () = msg_send![app, setApplicationIconImage: image];
    }
}

#[cfg(not(all(target_os = "macos", not(target_family = "wasm"))))]
pub fn apply_app_icon(style: AppIconStyle) {
    let _ = style;
}

#[cfg(test)]
mod tests {
    use super::AppIconStyle;

    #[test]
    fn each_style_maps_to_its_own_png() {
        const PNG_MAGIC: [u8; 4] = [0x89, b'P', b'N', b'G'];
        let mut seen: Vec<&[u8]> = Vec::new();
        for style in AppIconStyle::ALL {
            let bytes = style.png_bytes();
            assert!(bytes.len() > 1000, "{} icon looks truncated", style.label());
            assert_eq!(
                &bytes[..4],
                &PNG_MAGIC,
                "{} icon is not a PNG",
                style.label()
            );
            assert!(
                !seen.contains(&bytes),
                "{} icon reuses another style's bytes",
                style.label()
            );
            seen.push(bytes);
        }
        // The picker previews the same file the Dock is set from.
        assert_eq!(AppIconStyle::Default.asset_path(), "icons/dragent-icon.png");
        assert_eq!(
            AppIconStyle::Snow.asset_path(),
            "icons/dragent-icon-snow.png"
        );
        assert_eq!(
            AppIconStyle::Classic.asset_path(),
            "icons/dragent-icon-classic.png"
        );
    }

    #[test]
    fn cli_values_round_trip_and_reject_the_old_light_icon() {
        for style in AppIconStyle::ALL {
            assert_eq!(AppIconStyle::parse_cli(style.as_cli()), Some(style));
        }
        assert_eq!(AppIconStyle::parse_cli(" Snow "), Some(AppIconStyle::Snow));
        assert_eq!(AppIconStyle::parse_cli("silver"), Some(AppIconStyle::Snow));
        assert_eq!(AppIconStyle::parse_cli("3D"), Some(AppIconStyle::Default));
        assert_eq!(AppIconStyle::parse_cli("light"), None);
        assert_eq!(AppIconStyle::parse_cli(""), None);
    }

    #[test]
    fn styles_round_trip_through_json() {
        for (style, wire) in [
            (AppIconStyle::Default, "default"),
            (AppIconStyle::Snow, "snow"),
            (AppIconStyle::Classic, "classic"),
        ] {
            let json = serde_json::to_string(&style).unwrap();
            assert_eq!(json, format!("\"{wire}\""));
            assert_eq!(serde_json::from_str::<AppIconStyle>(&json).unwrap(), style);
        }
        assert_eq!(AppIconStyle::default(), AppIconStyle::Default);
        // Values saved by the first version of the picker.
        assert_eq!(
            serde_json::from_str::<AppIconStyle>("\"3d\"").unwrap(),
            AppIconStyle::Default
        );
        assert_eq!(
            serde_json::from_str::<AppIconStyle>("\"silver\"").unwrap(),
            AppIconStyle::Snow
        );
    }
}
