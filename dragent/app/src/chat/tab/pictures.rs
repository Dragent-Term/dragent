//! Pictures of a chat: how far each one is, and the viewer over the window.
//! Videos and audio sit here too, as tiles under the step or reply that
//! carried them.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use warpui::elements::{CrossAxisAlignment, Element, Flex, ParentElement};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::Vector2F;
use warpui::ViewHandle;

use super::acts::{Act, MediaAct, Tell};
use super::image_sites;
use super::menu::MenuOn;
use super::state::{is_image, ChatTab};
use crate::chat::layout::Line;
use crate::chat::media::{
    dimensions_of, duration_ms_of, frame_note_available, frame_png_at, initial_ms, is_audio_path,
    is_video_path, message_text, probe_video, render_audio_tile, render_image_row,
    render_image_viewer_with_frame, render_image_viewer_with_note, render_video_tile,
    render_web_permission, FrameState, ImageSource, MediaError, Player, Mark, Markup, TileState,
    VideoInfo, ViewerAction, ViewerState, WebPermissionChoice,
};
use crate::theme::Theme;
use crate::workspace::InputEditor;

/// Thumbnails side by side before the next row starts.
const A_ROW: usize = 4;

struct Viewer {
    all: Vec<PathBuf>,
    at: usize,
    state: ViewerState,
    /// Marks kept per picture while stepping through.
    marked: HashMap<PathBuf, Markup>,
    /// Noting a frame of a video, when the viewer was opened that way.
    frame: Option<FrameState>,
}

/// Read one frame in the background and answer on the tab's queue. The
/// folder is the chat's, for a relative video path.
fn spawn_frame_load(folder: PathBuf, tell: &Tell, path: PathBuf, at_ms: u64) {
    let (tell, shown) = (tell.clone(), path.clone());
    crate::bg::detach(move || {
        let local = ImageSource::local_in(folder, &shown).resolved_path();
        let png = local
            .as_deref()
            .and_then(|local| frame_png_at(local, at_ms))
            .map(Arc::new);
        let size = png.as_deref().and_then(|bytes| dimensions_of(bytes).ok());
        tell.act(Act::Media(MediaAct::FrameLoaded {
            path: shown,
            at_ms,
            png,
            size,
        }));
    });
}

/// What the tab still has to do about a viewer action.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewerAsk {
    Closed,
    Save(PathBuf),
    Copy(PathBuf),
    CopyPath(PathBuf),
    Open(PathBuf),
    /// Write the marked picture and put it in the message box.
    AddMarked(PathBuf),
}

/// Every picture of the conversation, in the order they were sent or made:
/// your attachments, a tool's pictures under its step, and pictures a reply
/// names in its text. Computed when the viewer opens.
pub fn chat_pictures(chat: &ChatTab) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf, out: &mut Vec<PathBuf>| {
        if !out.contains(&path) {
            out.push(path);
        }
    };
    for line in chat.conversation().lines(chat.open(), false) {
        match &line {
            Line::You { id, .. } => {
                for path in chat.pictures().of_message(id).iter().cloned() {
                    push(path, &mut out);
                }
            }
            Line::Step { .. } | Line::Run { .. } => {
                for path in chat.pictures().of_line(&line) {
                    push(path, &mut out);
                }
            }
            Line::Reply { text, .. } => {
                for path in pictures_in_text(text) {
                    push(path, &mut out);
                }
            }
            _ => {}
        }
    }
    out
}

/// Pictures a reply names, without its videos and audio.
fn pictures_in_text(text: &str) -> Vec<PathBuf> {
    let mut found = media_in_text(text);
    found.retain(|path| !is_video_path(path) && !is_audio_path(path));
    found
}

/// Pictures, videos and audio a reply shows: `![…](screens/after.png)`, or a
/// web address, which may answer with a picture whatever it is called.
pub fn media_in_text(text: &str) -> Vec<PathBuf> {
    use pulldown_cmark::{Event, Parser, Tag};
    let mut found: Vec<PathBuf> = Vec::new();
    if !text.contains("![") {
        return found;
    }
    for event in Parser::new(text) {
        let Event::Start(Tag::Image { dest_url, .. }) = event else {
            continue;
        };
        if web_address(Path::new(&*dest_url)).is_some() {
            let path = PathBuf::from(&*dest_url);
            if !found.contains(&path) {
                found.push(path);
            }
            continue;
        }
        let place = dest_url.strip_prefix("file://").unwrap_or(&dest_url);
        if place.contains("://") || place.starts_with("data:") {
            continue;
        }
        let path = PathBuf::from(decoded(place));
        let shown = is_image(&path) || is_video_path(&path) || is_audio_path(&path);
        if shown && !found.contains(&path) {
            found.push(path);
        }
    }
    found
}

/// `a%20b.png` as the file is called.
pub(super) fn decoded(place: &str) -> String {
    let field = place.replace('+', "%2B").replace('&', "%26");
    url::form_urlencoded::parse(field.as_bytes())
        .next()
        .filter(|_| !field.contains('='))
        .map_or_else(|| place.to_string(), |(name, _)| name.into_owned())
}

/// The address, when `path` is one and not a file.
pub fn web_address(path: &Path) -> Option<&str> {
    path.to_str().filter(|path| path.starts_with("https://") || path.starts_with("http://"))
}

#[derive(Default)]
pub struct PictureBook {
    /// Relative paths are the agent's, from the chat's folder.
    folder: PathBuf,
    states: HashMap<PathBuf, TileState>,
    /// Pictures from the web, fetched once.
    fetched: HashMap<PathBuf, Arc<Vec<u8>>>,
    /// Pictures a shared chat sent sealed, by the relative path they are named with.
    shared: HashMap<PathBuf, Arc<Vec<u8>>>,
    /// What probing found about each video.
    videos: HashMap<PathBuf, VideoInfo>,
    /// File length of each audio file, once read.
    audios: HashMap<PathBuf, Option<u64>>,
    /// The audio file playing now. Dropped, it stops.
    playing: Option<(PathBuf, Player)>,
    /// No player could play these: they offer Open instead.
    unplayable: HashSet<PathBuf>,
    /// Whether files that are only named are still there.
    there: HashMap<PathBuf, bool>,
    asked: RefCell<HashSet<PathBuf>>,
    viewer: Option<Viewer>,
}

/// A right click on `tile`, a video or audio, opens its menu.
fn with_menu(path: &Path, tell: &Tell, tile: Box<dyn Element>) -> Box<dyn Element> {
    let (path, tell) = (path.to_path_buf(), tell.clone());
    warpui_core::elements::EventHandler::new(tile)
        .on_right_mouse_down(move |_, _, at| {
            tell.act(Act::Menu(MenuOn::Media(path.clone()), at));
            warpui_core::elements::DispatchEventResult::StopPropagation
        })
        .finish()
}

impl PictureBook {
    pub fn new(folder: PathBuf) -> Self {
        PictureBook {
            folder,
            ..Default::default()
        }
    }

    /// A path that is a web address is a picture on the web.
    pub fn source(&self, path: &Path) -> ImageSource {
        match web_address(path) {
            Some(url) => {
                let source = ImageSource::web(url);
                match self.fetched.get(path) {
                    Some(bytes) => source.fetched(bytes.clone()),
                    None => source,
                }
            }
            None => match self.shared.get(path) {
                Some(data) => ImageSource::Bytes {
                    data: data.clone(),
                    name: path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned()),
                },
                None => ImageSource::local_in(&self.folder, path),
            },
        }
    }

    /// A picture that came sealed from the owner of a shared chat.
    pub fn set_shared(&mut self, path: PathBuf, bytes: Arc<Vec<u8>>) -> bool {
        let Ok(size) = dimensions_of(&bytes) else {
            return false;
        };
        self.shared.insert(path.clone(), bytes);
        self.states.insert(path, TileState::Ready { size });
        true
    }

    /// The site `path` waits for the person to allow.
    fn unasked_site(&self, path: &Path) -> Option<String> {
        if self.states.contains_key(path) {
            return None;
        }
        let url = web_address(path)?;
        ImageSource::web(url).web_site().filter(|site| !image_sites::allowed(site))
    }

    fn item(&self, path: &Path, tell: &Tell) -> (ImageSource, TileState) {
        let state = self.states.get(path).cloned().unwrap_or_else(|| {
            if self.asked.borrow_mut().insert(path.to_path_buf()) {
                tell.act(Act::LoadPicture(path.to_path_buf()));
            }
            TileState::Loading { size: None }
        });
        (self.source(path), state)
    }

    /// Look at the picture's header in the background.
    pub fn load(&mut self, path: PathBuf, tell: &Tell) {
        self.asked.borrow_mut().insert(path.clone());
        self.states
            .insert(path.clone(), TileState::Loading { size: None });
        let (source, tell) = (self.source(&path), tell.clone());
        crate::bg::detach(move || {
            let mut bytes = None;
            let size = if source.is_web() {
                source.load_bytes_blocking().and_then(|data| {
                    let size = dimensions_of(&data)?;
                    bytes = Some(Arc::new(data));
                    Ok(size)
                })
            } else {
                source.probe_dimensions_blocking()
            };
            let state = match size {
                Ok(size) => TileState::Ready { size },
                Err(error) => TileState::Failed { error },
            };
            tell.act(Act::PictureLoaded(path, state, bytes));
        });
    }

    pub fn loaded(&mut self, path: PathBuf, state: TileState, bytes: Option<Arc<Vec<u8>>>) {
        if let Some(bytes) = bytes {
            self.fetched.insert(path.clone(), bytes);
        }
        self.states.insert(path, state);
    }

    /// The viewer over every picture of the chat, opened on the one at
    /// `at` in `row`: stepping goes through all of them in order.
    pub fn every_picture(
        &self,
        chat: &ChatTab,
        row: &[PathBuf],
        at: usize,
    ) -> (Vec<PathBuf>, usize) {
        let all = chat_pictures(chat);
        if let Some(clicked) = row.get(at) {
            if let Some(position) = all.iter().position(|path| path == clicked) {
                return (all, position);
            }
        }
        (row.to_vec(), at.min(row.len().saturating_sub(1)))
    }

    /// `paths` as thumbnails, videos and audio as their tiles; a picture
    /// click opens the viewer on it. Runs of one kind stay together.
    pub fn shown(
        &self,
        paths: &[PathBuf],
        width: f32,
        theme: &Theme,
        ui: FamilyId,
        tell: &Tell,
    ) -> Box<dyn Element> {
        #[derive(PartialEq, Clone, Copy)]
        enum Kind {
            Image,
            Video,
            Audio,
        }
        fn kind_of(path: &Path) -> Kind {
            if is_video_path(path) {
                Kind::Video
            } else if is_audio_path(path) {
                Kind::Audio
            } else {
                Kind::Image
            }
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.0);
        let mut index = 0;
        while index < paths.len() {
            let kind = kind_of(&paths[index]);
            let start = index;
            while index < paths.len() && kind_of(&paths[index]) == kind {
                index += 1;
            }
            let run = &paths[start..index];
            match kind {
                Kind::Image => column = column.with_child(self.images_shown(run, width, theme, ui, tell)),
                Kind::Video => {
                    for path in run {
                        column = column.with_child(with_menu(path, tell, self.video_tile(path, width, theme, ui, tell)));
                    }
                }
                Kind::Audio => {
                    for path in run {
                        column = column.with_child(with_menu(path, tell, self.audio_tile(path, width, theme, ui, tell)));
                    }
                }
            }
        }
        column.finish()
    }

    /// Pictures as tiles; those of a site not allowed yet are one question
    /// a site.
    fn images_shown(
        &self,
        paths: &[PathBuf],
        width: f32,
        theme: &Theme,
        ui: FamilyId,
        tell: &Tell,
    ) -> Box<dyn Element> {
        let mut asking: Vec<(String, Vec<PathBuf>)> = Vec::new();
        let mut ready = Vec::new();
        for path in paths {
            let Some(site) = self.unasked_site(path) else {
                ready.push(path.clone());
                continue;
            };
            match asking.iter_mut().find(|(asked, _)| *asked == site) {
                Some((_, all)) => all.push(path.clone()),
                None => asking.push((site, vec![path.clone()])),
            }
        }
        if asking.is_empty() {
            return self.tiles(paths, width, theme, ui, tell);
        }
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.0);
        if !ready.is_empty() {
            column = column.with_child(self.tiles(&ready, width, theme, ui, tell));
        }
        for (site, all) in asking {
            let source = self.source(&all[0]);
            let tell = tell.clone();
            let choice: Arc<dyn Fn(WebPermissionChoice) + Send + Sync> = Arc::new(move |choice| {
                tell.act(Act::AllowPictures {
                    all: all.clone(),
                    site: site.clone(),
                    always: choice == WebPermissionChoice::Always,
                })
            });
            column = column.with_child(render_web_permission(&source, theme, ui, &choice));
        }
        column.finish()
    }

    fn video_tile(
        &self,
        path: &Path,
        width: f32,
        theme: &Theme,
        ui: FamilyId,
        tell: &Tell,
    ) -> Box<dyn Element> {
        let info = match self.videos.get(path) {
            Some(info) => info.clone(),
            None => {
                if self.asked.borrow_mut().insert(path.to_path_buf()) {
                    tell.act(Act::Media(MediaAct::LoadVideo(path.to_path_buf())));
                }
                VideoInfo::default()
            }
        };
        let on_open: crate::chat::media::Callback = {
            let (tell, path) = (tell.clone(), path.to_path_buf());
            Arc::new(move || tell.act(Act::Media(MediaAct::Open(path.clone()))))
        };
        // Noting a frame needs a frame to read: a local file, where the
        // system can make one. A web address never qualifies.
        let on_note: Option<crate::chat::media::Callback> =
            if frame_note_available() && self.source(path).resolved_path().is_some() {
                let cb: crate::chat::media::Callback = {
                    let (tell, path) = (tell.clone(), path.to_path_buf());
                    Arc::new(move || tell.act(Act::Media(MediaAct::NoteOnFrame(path.clone()))))
                };
                Some(cb)
            } else {
                None
            };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        render_video_tile(&self.source(path), &info, &name, width, theme, ui, on_open, on_note)
    }

    /// Probe a video in the background: its length and, where the system
    /// can, a still. A web address is not fetched for a still.
    pub fn load_video(&mut self, path: PathBuf, tell: &Tell) {
        self.asked.borrow_mut().insert(path.clone());
        self.videos.entry(path.clone()).or_default();
        let local = self.source(&path).resolved_path();
        let tell = tell.clone();
        crate::bg::detach(move || {
            let info = local
                .as_deref()
                .map(probe_video)
                .unwrap_or_default();
            tell.act(Act::Media(MediaAct::VideoLoaded(path, info)));
        });
    }

    pub fn video_loaded(&mut self, path: PathBuf, info: VideoInfo) {
        let duration = duration_ms_of(info.duration);
        self.videos.insert(path.clone(), info);
        if let Some(viewer) = &mut self.viewer {
            if let Some(frame) = &mut viewer.frame {
                if frame.path == path {
                    frame.set_duration(duration);
                }
            }
        }
    }

    /// Open the viewer on a frame of this video, at the moment the tile's
    /// still came from (or the nearest thing to it while that reads).
    pub fn view_frame(&mut self, path: PathBuf, tell: &Tell) {
        let info = self.videos.get(&path).cloned().unwrap_or_default();
        let duration = duration_ms_of(info.duration);
        let at_ms = initial_ms(duration);
        let mut frame = match info.still.clone() {
            Some(still) => FrameState::seeded(path.clone(), duration, at_ms, still, info.size),
            None => FrameState::new(path.clone(), duration),
        };
        let request = frame.next();
        self.viewer = Some(Viewer {
            all: vec![path.clone()],
            at: 0,
            state: ViewerState::default(),
            marked: HashMap::new(),
            frame: Some(frame),
        });
        if let Some(at_ms) = request {
            spawn_frame_load(self.folder.clone(), tell, path, at_ms);
        }
    }

    /// A frame came back; the next one asked for, if any, is read now.
    pub fn frame_loaded(
        &mut self,
        path: PathBuf,
        at_ms: u64,
        png: Option<Arc<Vec<u8>>>,
        size: Option<(u32, u32)>,
        tell: &Tell,
    ) {
        let Some(viewer) = &mut self.viewer else { return };
        let Some(frame) = viewer.frame.as_mut().filter(|frame| frame.path == path) else { return };
        if let Some(at_ms) = frame.landed(at_ms, png, size, &mut viewer.state.markup) {
            spawn_frame_load(self.folder.clone(), tell, path, at_ms);
        }
    }

    pub(super) fn audio_tile(
        &self,
        path: &Path,
        width: f32,
        theme: &Theme,
        ui: FamilyId,
        tell: &Tell,
    ) -> Box<dyn Element> {
        let size = match self.audios.get(path) {
            Some(size) => *size,
            None => {
                if self.asked.borrow_mut().insert(path.to_path_buf()) {
                    tell.act(Act::Media(MediaAct::LoadAudio(path.to_path_buf())));
                }
                None
            }
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let local = self.source(path).resolved_path();
        let can_play = local.is_some() && !self.unplayable.contains(path);
        let (tell_toggle, tell_open) = (tell.clone(), tell.clone());
        let toggle_path = path.to_path_buf();
        let on_toggle: crate::chat::media::Callback = Arc::new(move || {
            tell_toggle.act(Act::Media(MediaAct::ToggleAudio(toggle_path.clone())))
        });
        let open_path = path.to_path_buf();
        let on_open: crate::chat::media::Callback =
            Arc::new(move || tell_open.act(Act::Media(MediaAct::Open(open_path.clone()))));
        render_audio_tile(
            &name,
            size,
            self.playing.as_ref().is_some_and(|(playing, _)| playing == path),
            can_play,
            width,
            theme,
            ui,
            on_toggle,
            on_open,
        )
    }

    /// Read an audio file's length off the interface thread.
    pub fn load_audio(&mut self, path: PathBuf, tell: &Tell) {
        self.asked.borrow_mut().insert(path.clone());
        self.audios.entry(path.clone()).or_insert(None);
        let local = self.source(&path).resolved_path();
        let tell = tell.clone();
        crate::bg::detach(move || {
            let size = local
                .as_deref()
                .and_then(|local| std::fs::metadata(local).ok())
                .map(|meta| meta.len());
            tell.act(Act::Media(MediaAct::AudioLoaded(path, size)));
        });
    }

    pub fn audio_loaded(&mut self, path: PathBuf, size: Option<u64>) {
        self.audios.insert(path, size);
    }

    /// Play `path`, or stop it if it is playing. A second file takes over
    /// from the first.
    pub fn toggle_audio(&mut self, path: PathBuf, tell: &Tell) {
        let was = self.playing.take();
        if was.is_some_and(|(playing, _)| playing == path) {
            return;
        }
        let Some(local) = self.source(&path).resolved_path() else {
            return;
        };
        let (tell, file) = (tell.clone(), path.clone());
        let player = Player::start(local, move |played| {
            tell.act(Act::Media(MediaAct::AudioEnded(file, played)));
        });
        self.playing = Some((path, player));
    }

    /// Quiet, if `path` is what plays.
    pub fn stop_audio(&mut self, path: &Path) {
        if self.playing.as_ref().is_some_and(|(playing, _)| playing == path) {
            self.playing = None;
        }
    }

    pub fn audio_ended(&mut self, path: &Path, played: Result<(), ()>) {
        if self.playing.as_ref().is_some_and(|(playing, _)| playing == path) {
            self.playing = None;
        }
        if played.is_err() {
            self.unplayable.insert(path.to_path_buf());
        }
    }

    /// Whether a file that is only named is still there, once that is known.
    pub fn is_there(&self, path: &Path, tell: &Tell) -> Option<bool> {
        if self.asked.borrow_mut().insert(path.to_path_buf()) {
            tell.act(Act::Media(MediaAct::LookFor(path.to_path_buf())));
        }
        self.there.get(path).copied()
    }

    pub fn look_for(&mut self, path: PathBuf, tell: &Tell) {
        let (local, tell) = (self.source(&path).resolved_path(), tell.clone());
        crate::bg::detach(move || {
            let there = local.is_some_and(|local| local.exists());
            tell.act(Act::Media(MediaAct::LookedFor(path, there)));
        });
    }

    pub fn looked_for(&mut self, path: PathBuf, there: bool) {
        self.there.insert(path, there);
    }

    /// The marks on `path`, with the source and the pins' notes, to send
    /// back as a new picture. `None` when nothing is marked.
    pub fn marked(&self, path: &Path) -> Option<(ImageSource, Vec<Mark>, String)> {
        let viewer = self.viewer.as_ref()?;
        if viewer.all.get(viewer.at)? != path {
            return None;
        }
        let markup = &viewer.state.markup;
        (!markup.marks.is_empty()).then(|| {
            (
                self.source(path),
                markup.marks.clone(),
                markup.notes_text(),
            )
        })
    }

    /// The frame on screen for `path`, with its marks (possibly none) and
    /// the words it goes with: "At 0:12 in clip.mp4:", then the pins' notes.
    pub fn frame_marked(&self, path: &Path) -> Option<(ImageSource, Vec<Mark>, String)> {
        let viewer = self.viewer.as_ref()?;
        let frame = viewer.frame.as_ref()?;
        if frame.path != path {
            return None;
        }
        let (at_ms, png) = frame.ready()?;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let markup = &viewer.state.markup;
        let notes = if markup.marks.is_empty() {
            String::new()
        } else {
            markup.notes_text()
        };
        Some((
            ImageSource::Bytes {
                data: png,
                name: Some(name.clone()),
            },
            markup.marks.clone(),
            message_text(&name, at_ms, &notes),
        ))
    }

    /// The pin whose note is being written.
    pub fn editing_pin(&self) -> Option<usize> {
        self.viewer.as_ref()?.state.markup.editing_pin
    }

    pub fn set_pin_note(&mut self, note: &str) {
        if let Some(viewer) = &mut self.viewer {
            viewer.state.markup.set_pin_note(note);
        }
    }

    fn tiles(
        &self,
        paths: &[PathBuf],
        width: f32,
        theme: &Theme,
        ui: FamilyId,
        tell: &Tell,
    ) -> Box<dyn Element> {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.0);
        for (row, some) in paths.chunks(A_ROW).enumerate() {
            let items: Vec<_> = some.iter().map(|path| self.item(path, tell)).collect();
            let open: Arc<dyn Fn(usize) + Send + Sync> = {
                let (tell, all) = (tell.clone(), paths.to_vec());
                Arc::new(move |index| {
                    tell.act(Act::OpenPicture {
                        all: all.clone(),
                        at: row * A_ROW + index,
                    })
                })
            };
            let retry: Arc<dyn Fn(usize) + Send + Sync> = {
                let (tell, some) = (tell.clone(), some.to_vec());
                Arc::new(move |index| {
                    if let Some(path) = some.get(index) {
                        tell.act(Act::LoadPicture(path.clone()));
                    }
                })
            };
            let menu: Arc<dyn Fn(usize, Vector2F) + Send + Sync> = {
                let (tell, some) = (tell.clone(), some.to_vec());
                Arc::new(move |index, at| {
                    if let Some(path) = some.get(index) {
                        tell.act(Act::Menu(MenuOn::Picture(path.clone()), at));
                    }
                })
            };
            column = column.with_child(render_image_row(&items, width, theme, ui, &open, &retry, &menu));
        }
        column.finish()
    }

    pub fn viewing(&self) -> bool {
        self.viewer.is_some()
    }

    pub fn view(&mut self, all: Vec<PathBuf>, at: usize, tell: &Tell) {
        let at = at.min(all.len().saturating_sub(1));
        self.viewer = Some(Viewer {
            all,
            at,
            state: ViewerState::default(),
            marked: HashMap::new(),
            frame: None,
        });
        self.load_viewed(tell);
    }

    /// Close the viewer (after a marked picture was put in the box).
    pub fn close(&mut self) {
        self.viewer = None;
    }

    fn load_viewed(&mut self, tell: &Tell) {
        // A frame viewer reads frames, not the video as a picture.
        if self.viewer.as_ref().is_some_and(|viewer| viewer.frame.is_some()) {
            return;
        }
        let Some(path) = self
            .viewer
            .as_ref()
            .and_then(|viewer| viewer.all.get(viewer.at))
            .cloned()
        else {
            return;
        };
        if !self.states.contains_key(&path) {
            self.load(path, tell);
        }
    }

    pub fn say(&mut self, notice: crate::chat::media::ViewerNotice) {
        if let Some(viewer) = &mut self.viewer {
            viewer.state.notice = Some(notice);
        }
    }

    pub fn act(
        &mut self,
        action: &ViewerAction,
        viewport: (f32, f32),
        tell: &Tell,
    ) -> Option<ViewerAsk> {
        let folder = self.folder.clone();
        let viewer = self.viewer.as_mut()?;
        let path = viewer.all.get(viewer.at)?.clone();
        let step = match action {
            ViewerAction::Close => {
                // Escape finishes a pin note, then leaves markup, and only
                // then closes the viewer.
                if viewer.state.markup.escape()
                    != crate::chat::media::EscapeMark::Inactive
                {
                    return None;
                }
                self.viewer = None;
                return Some(ViewerAsk::Closed);
            }
            ViewerAction::Next if viewer.at + 1 < viewer.all.len() => viewer.at + 1,
            ViewerAction::Previous if viewer.at > 0 => viewer.at - 1,
            ViewerAction::Next | ViewerAction::Previous => return None,
            ViewerAction::Save => return Some(ViewerAsk::Save(path)),
            ViewerAction::CopyImage => return Some(ViewerAsk::Copy(path)),
            ViewerAction::CopyPath => return Some(ViewerAsk::CopyPath(path)),
            ViewerAction::OpenFile => return Some(ViewerAsk::Open(path)),
            ViewerAction::AddToMessage => {
                // A frame may be added unmarked.
                let ready = match &viewer.frame {
                    Some(frame) => frame.ready().is_some(),
                    None => !viewer.state.markup.marks.is_empty(),
                };
                if !ready {
                    return None;
                }
                return Some(ViewerAsk::AddMarked(path));
            }
            ViewerAction::SeekFrame(ms) => {
                let request = match &mut viewer.frame {
                    Some(frame) => frame.seek(*ms, &mut viewer.state.markup),
                    None => None,
                };
                if let Some(at_ms) = request {
                    spawn_frame_load(folder, tell, path, at_ms);
                }
                return None;
            }
            ViewerAction::StepFrame(delta) => {
                let request = match &mut viewer.frame {
                    Some(frame) => frame.step(*delta, &mut viewer.state.markup),
                    None => None,
                };
                if let Some(at_ms) = request {
                    spawn_frame_load(folder, tell, path, at_ms);
                }
                return None;
            }
            ViewerAction::Retry => {
                // In a frame viewer a retry asks for the frame again.
                if let Some(frame) = &mut viewer.frame {
                    if let Some(at_ms) = frame.next() {
                        spawn_frame_load(folder, tell, path, at_ms);
                    }
                    return None;
                }
                self.load(path, tell);
                return None;
            }
            // The picture is still another moment's: a mark would miss.
            ViewerAction::MarkDown(_) | ViewerAction::MarkMove(_)
                if viewer.frame.as_ref().is_some_and(|frame| frame.ready().is_none()) =>
            {
                return None;
            }
            zoom_or_pan => {
                let size = match (&viewer.frame, self.states.get(&path)) {
                    (Some(frame), _) => frame.size,
                    (_, Some(TileState::Ready { size })) => Some(*size),
                    _ => None,
                };
                viewer.state.apply(zoom_or_pan, size, viewport);
                return None;
            }
        };
        // Step through: keep this picture's marks, restore the next one's.
        let mut stash = std::mem::take(&mut viewer.state.markup);
        stash.discard_current();
        let (active, tool, color) = (stash.active, stash.tool, stash.color);
        viewer.marked.insert(path, stash);
        viewer.at = step;
        viewer.state = viewer.state.next_picture();
        viewer.state.markup = Markup::armed(active, tool, color);
        if let Some(next) = viewer.all.get(step).cloned() {
            if let Some(saved) = viewer.marked.remove(&next) {
                viewer.state.markup = saved;
            }
        }
        self.load_viewed(tell);
        None
    }

    /// The viewer, when open: it covers a window of `viewport` size.
    /// `note` is the field a pin's note is written in, when there is one.
    pub fn render_viewer(
        &self,
        viewport: (f32, f32),
        theme: &Theme,
        ui: FamilyId,
        tell: &Tell,
        note: Option<&ViewHandle<InputEditor>>,
    ) -> Option<Box<dyn Element>> {
        let viewer = self.viewer.as_ref()?;
        let act: Arc<dyn Fn(ViewerAction) + Send + Sync> = {
            let tell = tell.clone();
            Arc::new(move |action| tell.act(Act::Viewer(action)))
        };
        // Noting a frame: the viewed picture is the frame on screen (the
        // old one while a newer one is on its way), under a time bar.
        if let Some(frame) = &viewer.frame {
            let path = &frame.path;
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let item = match frame.shown() {
                Some((_, png)) => (
                    ImageSource::Bytes {
                        data: png,
                        name: Some(name),
                    },
                    frame.size.map_or(
                        TileState::Loading { size: None },
                        |size| TileState::Ready { size },
                    ),
                ),
                None => match &frame.failed {
                    Some(why) => (
                        self.source(path),
                        TileState::Failed {
                            error: MediaError::Failed(why.clone()),
                        },
                    ),
                    None => (
                        self.source(path),
                        TileState::Loading { size: frame.size },
                    ),
                },
            };
            return Some(render_image_viewer_with_frame(
                &[item],
                0,
                &viewer.state,
                viewport,
                theme,
                ui,
                &act,
                note,
                Some(frame.view()),
            ));
        }
        let items: Vec<_> = viewer
            .all
            .iter()
            .map(|path| self.item(path, tell))
            .collect();
        Some(render_image_viewer_with_note(
            &items,
            viewer.at,
            &viewer.state,
            viewport,
            theme,
            ui,
            &act,
            note,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_picture_waits_to_be_allowed_and_a_file_does_not() {
        let mut book = PictureBook::new("/work/app".into());
        let web = PathBuf::from("https://pictures.example/a/cat.png?w=2");
        assert_eq!(book.unasked_site(&web).as_deref(), Some("pictures.example"));
        assert_eq!(book.unasked_site(Path::new("shots/cat.png")), None);
        assert_eq!(
            book.source(Path::new("shots/cat.png")).resolved_path(),
            Some("/work/app/shots/cat.png".into())
        );
        // On the person's own network: refused, not asked about.
        assert_eq!(book.unasked_site(Path::new("http://192.168.0.1/cat.png")), None);

        // Once it is here it is not fetched again.
        let bytes = Arc::new(vec![1, 2, 3]);
        book.loaded(web.clone(), TileState::Ready { size: (1, 1) }, Some(bytes));
        assert_eq!(book.unasked_site(&web), None);
        assert_eq!(book.source(&web).load_bytes_blocking().unwrap(), [1, 2, 3]);
    }

    #[test]
    fn an_allowed_site_is_not_asked_about_again() {
        let book = PictureBook::default();
        let path = Path::new("https://allowed.example/1.png");
        assert!(book.unasked_site(path).is_some());
        image_sites::allow("allowed.example".into());
        assert_eq!(book.unasked_site(path), None);
    }

    fn entry(seq: u64, event: dragent_host::chat::ChatEvent) -> dragent_host::chat::Entry {
        dragent_host::chat::Entry {
            seq,
            turn: 1,
            at_ms: seq as i64 * 1000,
            event,
        }
    }

    fn tool_event(id: &str) -> dragent_host::chat::ChatEvent {
        use dragent_host::chat::{Tool, ToolStatus};
        dragent_host::chat::ChatEvent::Tool(Tool {
            id: id.into(),
            title: String::new(),
            kind: "execute".into(),
            status: ToolStatus::Running,
            name: "shell".into(),
            files: vec![],
            changes: vec![],
            parent: None,
            input: None,
        })
    }

    #[test]
    fn every_picture_of_the_chat_in_the_order_they_came() {
        use dragent_host::chat::ChatEvent;
        use uuid::Uuid;
        let mut chat = ChatTab::new("claude");
        let you = Uuid::from_u128(1);
        chat.take(super::super::state::News::Entries(vec![
            entry(
                1,
                ChatEvent::You {
                    id: you,
                    text: "look at this".into(),
                    files: vec![PathBuf::from("shots/attached.png")],
                    steered: false,
                    from: None,
                },
            ),
            entry(2, tool_event("t1")),
            entry(
                3,
                ChatEvent::ToolUpdate {
                    id: "t1".into(),
                    title: None,
                    status: None,
                    output: None,
                    exit_code: None,
                    changes: vec![],
                    images: vec![PathBuf::from("shots/tool.png")],
                },
            ),
            entry(
                4,
                ChatEvent::Text {
                    reply: "r1".into(),
                    text: "Done. ![](shots/after.png) again ![](shots/attached.png)"
                        .to_string(),
                },
            ),
        ]));
        let all = chat_pictures(&chat);
        assert_eq!(
            all,
            [
                PathBuf::from("shots/attached.png"),
                PathBuf::from("shots/tool.png"),
                PathBuf::from("shots/after.png"),
            ],
            "attachments, then the tool's, then the reply's — each once"
        );

        // Opening any one steps through all of them, at its own place.
        let book = PictureBook::default();
        let (list, at) = book.every_picture(&chat, &[PathBuf::from("shots/tool.png")], 0);
        assert_eq!(list, all);
        assert_eq!(at, 1);
        // A picture the chat does not know falls back to its own row.
        let (list, at) = book.every_picture(&chat, &[PathBuf::from("elsewhere.png")], 0);
        assert_eq!(list, [PathBuf::from("elsewhere.png")]);
        assert_eq!(at, 0);
    }

    #[test]
    fn stepping_keeps_each_pictures_marks_and_escape_goes_first() {
        use crate::chat::media::{MarkColor, MarkTool, Markup};
        let (tell, _acts) = Tell::new();
        let mut book = PictureBook::new("/work/app".into());
        book.view(
            vec![
                PathBuf::from("a.png"),
                PathBuf::from("b.png"),
                PathBuf::from("c.png"),
            ],
            0,
            &tell,
        );
        let viewport = (1000.0, 800.0);
        // Mark picture a (states are empty, so coordinates only need the
        // apply path; use the markup directly through the viewer state).
        {
            let viewer = book.viewer.as_mut().unwrap();
            viewer.state.markup = Markup::armed(true, MarkTool::Pin, MarkColor::Red);
            viewer.state.markup.down((10.0, 10.0));
        }
        // Next: b has no marks; a's pin is kept aside.
        assert_eq!(book.act(&ViewerAction::Next, viewport, &tell), None);
        assert_eq!(book.viewer.as_ref().unwrap().at, 1);
        assert!(book.viewer.as_ref().unwrap().state.markup.marks.is_empty());
        // Back: a's pin is there again, still editing finished.
        assert_eq!(book.act(&ViewerAction::Previous, viewport, &tell), None);
        let viewer = book.viewer.as_ref().unwrap();
        assert_eq!(viewer.state.markup.marks.len(), 1);
        assert!(viewer.state.markup.editing_pin.is_none());
        // Escape (as Close) leaves markup first; it does not close.
        assert_eq!(book.act(&ViewerAction::Close, viewport, &tell), None);
        assert!(book.viewing());
        assert!(!book.viewer.as_ref().unwrap().state.markup.active);
        // And now Escape closes.
        assert_eq!(
            book.act(&ViewerAction::Close, viewport, &tell),
            Some(ViewerAsk::Closed)
        );
        assert!(!book.viewing());
    }

    fn solid_png(r: u8, g: u8, b: u8) -> Arc<Vec<u8>> {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([r, g, b, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        Arc::new(out)
    }

    #[test]
    fn noting_a_frame_keeps_marks_by_moment_and_adds_unmarked() {
        use crate::chat::media::{MarkColor, MarkTool, Markup};
        let (tell, _acts) = Tell::new();
        let mut book = PictureBook::new("/work/app".into());
        let video = PathBuf::from("clip.mp4");
        book.videos.insert(
            video.clone(),
            VideoInfo {
                duration: Some(65.0),
                size: Some((4, 4)),
                still: Some(solid_png(255, 0, 0)),
            },
        );
        book.view_frame(video.clone(), &tell);
        let viewport = (1000.0, 800.0);

        // Opened a second in. The tile's still may be of another moment: it
        // can't be added until the frame itself is read.
        assert!(book.frame_marked(&video).is_none());
        book.act(&ViewerAction::MarkDown((500.0, 400.0)), viewport, &tell);
        book.frame_loaded(video.clone(), 1_000, Some(solid_png(255, 0, 0)), Some((4, 4)), &tell);
        // An unmarked frame can be added, with the moment as its only line.
        let (_, marks, text) = book.frame_marked(&video).expect("a frame is shown");
        assert!(marks.is_empty());
        assert_eq!(text, "At 0:01 in clip.mp4:");
        assert_eq!(
            book.act(&ViewerAction::AddToMessage, viewport, &tell),
            Some(ViewerAsk::AddMarked(video.clone()))
        );

        // Mark this moment, then seek: its frame stays until the new one
        // lands, and the new moment starts unmarked.
        {
            let viewer = book.viewer.as_mut().unwrap();
            viewer.state.markup = Markup::armed(true, MarkTool::Pin, MarkColor::Red);
            viewer.state.markup.down((1.0, 1.0));
            viewer.state.markup.set_pin_note("first");
        }
        assert_eq!(book.act(&ViewerAction::SeekFrame(12_000), viewport, &tell), None);
        {
            let frame = book.viewer.as_ref().unwrap().frame.as_ref().unwrap();
            assert_eq!(frame.present_ms, Some(1_000));
            assert_eq!(frame.reading, Some(12_000));
            assert!(book.frame_marked(&video).is_none(), "not the moment asked for yet");
        }
        assert!(book.viewer.as_ref().unwrap().state.markup.marks.is_empty());
        book.frame_loaded(video.clone(), 12_000, Some(solid_png(0, 0, 255)), Some((4, 4)), &tell);
        let (_, marks, text) = book.frame_marked(&video).expect("the new frame is shown");
        assert!(marks.is_empty());
        assert_eq!(text, "At 0:12 in clip.mp4:");

        // Step on a second, then back to the start: the pin is kept.
        assert_eq!(book.act(&ViewerAction::StepFrame(1_000), viewport, &tell), None);
        assert_eq!(book.viewer.as_ref().unwrap().frame.as_ref().unwrap().at_ms, 13_000);
        assert_eq!(book.act(&ViewerAction::SeekFrame(1_000), viewport, &tell), None);
        assert_eq!(
            book.viewer.as_ref().unwrap().state.markup.notes_text(),
            "1. first"
        );

        // A stale frame answer is ignored: the shown frame does not move.
        book.frame_loaded(video.clone(), 12_000, Some(solid_png(0, 255, 0)), Some((4, 4)), &tell);
        assert_eq!(
            book.viewer.as_ref().unwrap().frame.as_ref().unwrap().present_ms,
            Some(12_000)
        );
    }
}
