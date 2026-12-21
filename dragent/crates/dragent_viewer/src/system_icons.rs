//! The machine's own file-manager icon: Finder on macOS, File Explorer on
//! Windows, the default file manager (Nautilus, Dolphin, Nemo, Thunar, …) on
//! Linux. It is read from the system once, in the background, and drawn as an
//! image; until it is ready, or on a machine where it can't be found, the
//! plain folder glyph stands in.

#[allow(unused_imports)]
use std::path::{Path, PathBuf};
use std::sync::Mutex;

enum Lookup {
    NotStarted,
    Running,
    Done(Option<String>),
}

static FILE_MANAGER: Mutex<Lookup> = Mutex::new(Lookup::NotStarted);

/// Path of an image file holding the system file manager's icon, if it has
/// been found. The first call starts the lookup and returns `None`.
pub fn file_manager_icon_path() -> Option<String> {
    let Ok(mut state) = FILE_MANAGER.lock() else {
        return None;
    };
    match &*state {
        Lookup::Done(path) => path.clone(),
        Lookup::Running => None,
        Lookup::NotStarted => {
            *state = Lookup::Running;
            drop(state);
            #[cfg(not(target_family = "wasm"))]
            {
                let spawned = std::thread::Builder::new()
                    .name("file-manager-icon".into())
                    .spawn(|| {
                        let found =
                            find_file_manager_icon().map(|p| p.to_string_lossy().into_owned());
                        if let Ok(mut state) = FILE_MANAGER.lock() {
                            *state = Lookup::Done(found);
                        }
                    });
                if spawned.is_err() {
                    if let Ok(mut state) = FILE_MANAGER.lock() {
                        *state = Lookup::Done(None);
                    }
                }
            }
            #[cfg(target_family = "wasm")]
            if let Ok(mut state) = FILE_MANAGER.lock() {
                *state = Lookup::Done(None);
            }
            None
        }
    }
}

/// Where converted icons are kept between launches.
#[cfg(any(target_os = "macos", windows))]
fn icon_cache_dir() -> PathBuf {
    dragent_paths::home().join("cache").join("system-icons")
}

/// A converted icon is kept only if it is a real, non-empty file.
#[cfg(any(target_os = "macos", windows))]
fn usable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

/// Finder's icon, converted once from its `.icns` with the built-in `sips`.
#[cfg(target_os = "macos")]
fn find_file_manager_icon() -> Option<PathBuf> {
    let out = icon_cache_dir().join("finder-v1.png");
    if usable(&out) {
        return Some(out);
    }
    let source = [
        "/System/Library/CoreServices/Finder.app/Contents/Resources/Finder.icns",
        "/System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/FinderIcon.icns",
    ]
    .into_iter()
    .map(Path::new)
    .find(|p| p.is_file())?;
    std::fs::create_dir_all(out.parent()?).ok()?;
    let tmp = out.with_extension("png.tmp");
    let status = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "png", "-Z", "64"])
        .arg(source)
        .arg("--out")
        .arg(&tmp)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    if !status.success() || !usable(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    std::fs::rename(&tmp, &out).ok()?;
    Some(out)
}

/// File Explorer's icon, taken from `explorer.exe` once with the system's
/// own PowerShell and saved as a PNG.
#[cfg(windows)]
fn find_file_manager_icon() -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let out = icon_cache_dir().join("explorer-v1.png");
    if usable(&out) {
        return Some(out);
    }
    let windir = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let explorer = windir.join("explorer.exe");
    if !explorer.is_file() {
        return None;
    }
    std::fs::create_dir_all(out.parent()?).ok()?;
    let tmp = out.with_extension("png.tmp");
    // Paths go in through the environment, so no quoting can break the script.
    let script = "Add-Type -AssemblyName System.Drawing; \
        $icon = [System.Drawing.Icon]::ExtractAssociatedIcon($env:DRAGENT_ICON_SOURCE); \
        $icon.ToBitmap().Save($env:DRAGENT_ICON_OUT, [System.Drawing.Imaging.ImageFormat]::Png)";
    let powershell = windir.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let status = std::process::Command::new(if powershell.is_file() {
        powershell.into_os_string()
    } else {
        "powershell.exe".into()
    })
    .args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ])
    .env("DRAGENT_ICON_SOURCE", &explorer)
    .env("DRAGENT_ICON_OUT", &tmp)
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .creation_flags(CREATE_NO_WINDOW)
    .status()
    .ok()?;
    if !status.success() || !usable(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    let _ = std::fs::remove_file(&out);
    std::fs::rename(&tmp, &out).ok()?;
    Some(out)
}

/// The default file manager's icon from the desktop's icon themes: the app
/// set to open folders (`xdg-mime`), then the usual file managers.
#[cfg(all(unix, not(target_os = "macos"), not(target_family = "wasm")))]
fn find_file_manager_icon() -> Option<PathBuf> {
    let data_dirs = linux::data_dirs();
    let mut names: Vec<String> = Vec::new();
    if let Some(desktop) = linux::default_folder_app() {
        if let Some(icon) = linux::desktop_icon(&data_dirs, &desktop) {
            let as_path = PathBuf::from(&icon);
            if as_path.is_absolute() {
                if as_path.is_file() {
                    return Some(as_path);
                }
            } else {
                names.push(icon);
            }
        }
    }
    for name in linux::FALLBACK_NAMES {
        if !names.iter().any(|n| n == name) {
            names.push((*name).to_string());
        }
    }
    names
        .iter()
        .find_map(|name| linux::theme_icon(&data_dirs, name))
}

#[cfg(all(unix, not(target_os = "macos"), not(target_family = "wasm")))]
mod linux {
    use std::path::{Path, PathBuf};

    pub(super) const FALLBACK_NAMES: &[&str] = &[
        "org.gnome.Nautilus",
        "system-file-manager",
        "org.kde.dolphin",
        "nemo",
        "org.xfce.thunar",
        "thunar",
        "caja",
        "pcmanfm",
        "file-manager",
        "folder",
    ];

    const THEMES: &[&str] = &[
        "hicolor",
        "Adwaita",
        "breeze",
        "breeze-dark",
        "Papirus",
        "Yaru",
        "elementary",
        "Mint-Y",
        "gnome",
    ];

    const SIZES: &[&str] = &[
        "scalable", "256x256", "128x128", "96x96", "64x64", "48x48", "32x32",
    ];

    /// `$XDG_DATA_HOME` then `$XDG_DATA_DIRS`, plus Flatpak and Snap exports.
    pub(super) fn data_dirs() -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        match std::env::var_os("XDG_DATA_HOME") {
            Some(dir) if !dir.is_empty() => dirs.push(PathBuf::from(dir)),
            _ => {
                if let Some(home) = &home {
                    dirs.push(home.join(".local/share"));
                }
            }
        }
        let system = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
        dirs.extend(
            system
                .split(':')
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
        );
        if let Some(home) = &home {
            dirs.push(home.join(".local/share/flatpak/exports/share"));
        }
        dirs.push(PathBuf::from("/var/lib/flatpak/exports/share"));
        dirs.push(PathBuf::from("/var/lib/snapd/desktop"));
        let mut seen = std::collections::HashSet::new();
        dirs.retain(|d| seen.insert(d.clone()));
        dirs
    }

    /// The desktop file set to open folders, e.g. `org.gnome.Nautilus.desktop`.
    pub(super) fn default_folder_app() -> Option<String> {
        let output = std::process::Command::new("xdg-mime")
            .args(["query", "default", "inode/directory"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
        (!name.is_empty()).then_some(name)
    }

    /// The `Icon=` of a desktop file in `[Desktop Entry]`.
    pub(super) fn desktop_icon(data_dirs: &[PathBuf], desktop: &str) -> Option<String> {
        let text = data_dirs
            .iter()
            .map(|dir| dir.join("applications").join(desktop))
            .find_map(|path| std::fs::read_to_string(path).ok())?;
        parse_icon_key(&text)
    }

    pub(super) fn parse_icon_key(text: &str) -> Option<String> {
        let mut in_entry = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_entry = line == "[Desktop Entry]";
                continue;
            }
            if in_entry {
                if let Some(value) = line.strip_prefix("Icon=") {
                    let value = value.trim();
                    if !value.is_empty() {
                        return Some(value.to_string());
                    }
                }
            }
        }
        None
    }

    /// An icon by name: themes under each data dir, then `pixmaps`.
    pub(super) fn theme_icon(data_dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
        let home_icons = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".icons"));
        let mut roots: Vec<PathBuf> = home_icons.into_iter().collect();
        roots.extend(data_dirs.iter().map(|d| d.join("icons")));
        for root in &roots {
            for theme in THEMES {
                let theme_dir = root.join(theme);
                if !theme_dir.is_dir() {
                    continue;
                }
                for size in SIZES {
                    // `<size>/apps` (freedesktop, Papirus) and `apps/<n>` (breeze).
                    let short = size.split('x').next().unwrap_or(size);
                    for dir in [
                        theme_dir.join(size).join("apps"),
                        theme_dir.join("apps").join(short),
                    ] {
                        if let Some(found) = image_in(&dir, name) {
                            return Some(found);
                        }
                    }
                }
            }
        }
        data_dirs
            .iter()
            .map(|d| d.join("pixmaps"))
            .chain(std::iter::once(PathBuf::from("/usr/share/pixmaps")))
            .find_map(|dir| image_in(&dir, name))
    }

    fn image_in(dir: &Path, name: &str) -> Option<PathBuf> {
        ["svg", "png"]
            .into_iter()
            .map(|ext| dir.join(format!("{name}.{ext}")))
            .find(|p| p.is_file())
    }

    #[cfg(test)]
    mod tests {
        use super::parse_icon_key;

        #[test]
        fn reads_icon_from_desktop_entry_only() {
            let text = "[Desktop Entry]\nName=Files\nIcon=org.gnome.Nautilus\n\n[Desktop Action new]\nIcon=other\n";
            assert_eq!(parse_icon_key(text).as_deref(), Some("org.gnome.Nautilus"));
            let text = "[Desktop Action x]\nIcon=other\n[Desktop Entry]\nName=Files\n";
            assert_eq!(parse_icon_key(text), None);
        }
    }
}

#[cfg(not(any(target_os = "macos", windows, all(unix, not(target_family = "wasm")))))]
#[allow(dead_code)]
fn find_file_manager_icon() -> Option<PathBuf> {
    None
}
