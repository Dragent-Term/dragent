//! Images and screenshots in chat: where they come from ([`source`]), how
//! they sit in a reply ([`tile`]), the viewer ([`viewer`]), drawing on a
//! picture ([`markup`]), and video ([`video`]) and audio ([`audio`]) tiles.
//!
//! The caller owns all state: it keeps a [`tile::TileState`] per image and
//! a [`viewer::ViewerState`] while viewing, and applies the callbacks and
//! actions described here. The only shared state is warpui's image cache.

pub mod audio;
pub mod frame;
pub mod markup;
pub mod source;
pub mod tile;
pub mod video;
pub mod viewer;
mod viewer_view;

pub use audio::{format_size as audio_size_text, is_audio_path, render_audio_tile, Player};
pub use markup::{
    compose_marked_png, picture_point as markup_picture_point, EscapeMark, Mark, MarkColor,
    Markup, MarkupCanvas, MarkTool,
};
pub use source::{
    accepted_extension, check_web_url, dimensions_of, fetch_web_image, sniff_kind,
    validate_image_bytes, ImageKind, ImageSource, MediaError, MAX_IMAGE_BYTES,
};
pub use tile::{
    fit_size, render_image_row, render_image_tile, render_web_permission, shared_row_boxes,
    tile_box_size, Callback, TileState, WebPermissionChoice,
};
pub use frame::{
    duration_ms_of, format_ms, frame_note_available, frame_png_at, initial_ms, message_text,
    render_time_bar, time_label, FrameState, FrameView, FRAME_STEP_MS, SECOND_STEP_MS,
};
pub use video::{
    format_duration, is_video_path, probe_video, render_video_tile, still_png_at, VideoInfo,
};
pub use viewer::{
    copy_path_text, fitted_size, key_action, picture_rect, prepare_clipboard_image,
    save_image_copy, wheel_zoom_factor, ViewerAction, ViewerNotice, ViewerState,
};
pub use viewer_view::{
    render_image_viewer, render_image_viewer_with_frame, render_image_viewer_with_note,
};
