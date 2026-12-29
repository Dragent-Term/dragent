//! Audio in a reply: a tile with the file's name and size, and Play/Stop
//! through whichever player the system already has — the same programs
//! notification sounds use. When none can start, the tile offers Open.

use std::path::Path;

use warpui::color::ColorU;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Flex, MainAxisAlignment, ParentElement, Text,
};
use warpui::fonts::FamilyId;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::tile::{media_button, Callback};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

/// True when `path` names an audio type a reply may carry.
pub fn is_audio_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("mp3" | "wav" | "m4a" | "ogg" | "flac" | "aac" | "opus")
    )
}

/// A file size as a person reads it: "820 KB", "1.2 MB".
pub fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{} KB", (bytes as f64 / KB as f64).round() as u64)
    } else if bytes < GB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    }
}

fn words(content: impl Into<String>, ui: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Text::new(content.into(), ui, text_size(size))
        .with_color(color)
        .finish()
}

/// One audio file in a reply. `size` is the file's length once read;
/// `playing` shows Stop instead of Play; without a player (`can_play`
/// false) Open is offered instead.
#[allow(clippy::too_many_arguments)]
pub fn render_audio_tile(
    name: &str,
    size: Option<u64>,
    playing: bool,
    can_play: bool,
    max_width: f32,
    theme: &Theme,
    ui: FamilyId,
    on_toggle: Callback,
    on_open: Callback,
) -> Box<dyn Element> {
    let mut texts = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(2.0)
        .with_child(words(name.to_string(), ui, 12.5, theme.main_text()));
    if let Some(size) = size {
        texts = texts.with_child(words(format_size(size), ui, 11.5, theme.sub_text()));
    }
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(
            Container::new(render_icon(AppIcon::File, theme.sub_text(), 18.0))
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .with_background_color(theme.surface_2())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish(),
        )
        .with_child(texts.finish());
    if can_play {
        row = row.with_child(
            Flex::row()
                .with_main_axis_alignment(MainAxisAlignment::End)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(media_button(
                    if playing {
                        crate::i18n::translate_static("chat.media.stop-audio", "Stop")
                    } else {
                        crate::i18n::translate_static("chat.media.play-audio", "Play")
                    },
                    !playing,
                    theme,
                    ui,
                    on_toggle,
                ))
                .finish(),
        );
    } else {
        row = row.with_child(media_button(
            crate::i18n::translate_static("chat.media.open-video", "Open"),
            false,
            theme,
            ui,
            on_open,
        ));
    }
    Container::new(row.finish())
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(8.0)
        .with_padding_bottom(8.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .finish()
}

/// One file being played by the system's own player, as notification sounds
/// are. Dropped, it stops.
pub struct Player(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Player {
    /// Play `path` on a thread of its own; `ended` hears once it is over, with
    /// an error when nothing here can play it.
    pub fn start(
        path: std::path::PathBuf,
        ended: impl FnOnce(Result<(), ()>) + Send + 'static,
    ) -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = stop.clone();
        crate::bg::detach(move || ended(play(&path, &stopped)));
        Player(stop)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(target_family = "wasm")]
fn play(_: &Path, _: &std::sync::atomic::AtomicBool) -> Result<(), ()> {
    Err(())
}

#[cfg(not(target_family = "wasm"))]
fn play(path: &Path, stop: &std::sync::atomic::AtomicBool) -> Result<(), ()> {
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering::Relaxed;

    use crate::process_ext::NoWindow;

    let file = path.to_string_lossy().into_owned();
    let players: Vec<(&str, Vec<String>)> = if cfg!(target_os = "macos") {
        vec![("/usr/bin/afplay", vec![file])]
    } else if cfg!(windows) {
        // The system's own sound player knows only this kind.
        if path.extension().is_none_or(|kind| !kind.eq_ignore_ascii_case("wav")) {
            return Err(());
        }
        let quoted = file.replace('\'', "''");
        let script = format!("(New-Object System.Media.SoundPlayer '{quoted}').PlaySync()");
        let flags = ["-NoProfile", "-NonInteractive", "-Command"].map(String::from);
        vec![("powershell", flags.into_iter().chain([script]).collect())]
    } else {
        vec![("pw-play", vec![file.clone()]), ("paplay", vec![file])]
    };
    for (program, args) in players {
        let started = Command::new(program)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .no_window()
            .spawn();
        let Ok(mut child) = started else { continue };
        loop {
            if stop.load(Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(());
            }
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(80)),
            }
        }
    }
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_people_read_them() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1024), "1 KB");
        assert_eq!(format_size(1500), "1 KB");
        assert_eq!(format_size(820 * 1024), "820 KB");
        assert_eq!(format_size(1024 * 1024), "1.0 MB");
        assert_eq!(format_size(3 * 1024 * 1024 / 2), "1.5 MB");
        assert_eq!(format_size(2 * 1024 * 1024 * 1024), "2.0 GB");
    }

    #[test]
    fn audio_extensions_are_recognised() {
        for name in ["a.mp3", "b.WAV", "c.m4a", "d.ogg", "e.flac"] {
            assert!(is_audio_path(Path::new(name)), "{name}");
        }
        for name in ["a.png", "clip.mp4", "notes.txt", "noext"] {
            assert!(!is_audio_path(Path::new(name)), "{name}");
        }
    }
}
