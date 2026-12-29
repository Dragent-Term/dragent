//! The "Agent chat" tab: a conversation with an agent that runs on the host
//! and goes on without the app. [`view::ChatTabView`] is the tab,
//! [`state`] what it knows, [`link`] its line to the host.

pub(crate) mod account;
pub(crate) mod acts;
mod answer_files;
mod answering;
pub mod address;
pub mod close_prompt;
pub mod crew;
mod commands;
mod control;
#[cfg(test)]
mod copy_tests;
#[cfg(test)]
mod control_tests;
#[cfg(test)]
mod hand_over_tests;
#[cfg(not(target_family = "wasm"))]
mod diagram;
mod drafting;
pub mod drafts;
mod box_state;
mod commenting;
#[cfg(test)]
mod commenting_tests;
mod compact_first;
pub(crate) mod hand_over;
mod highlight;
mod find;
pub(crate) mod goal;
pub(crate) mod image_sites;
pub(crate) mod looked;
#[cfg(test)]
mod looked_tests;
mod install;
mod job_output;
mod keys;
pub mod link;
mod links;
mod marks;
mod menu;
mod media_acts;
mod others;
pub(crate) mod pages;
mod kept;
#[cfg(test)]
mod kept_tests;
mod phone;
pub(crate) mod picture_host;
mod previewing;
pub(crate) mod pictures;
mod pinned;
pub mod project;
pub mod remember;
mod reading;
#[cfg(not(target_family = "wasm"))]
pub mod remote;
mod row_acts;
mod rows;
#[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
pub(crate) mod share;
mod side;
mod side_head;
#[cfg(test)]
mod side_tests;
#[cfg(all(test, feature = "e2ee", not(target_family = "wasm")))]
mod share_tests;
mod sign_ins;
mod signed;
#[cfg(not(target_family = "wasm"))]
pub(crate) use signed::known_signed_out;
pub mod state;
#[cfg(test)]
mod tests;
mod to_agent;
pub mod view;
#[cfg(test)]
mod speed_tests;
#[cfg(test)]
mod test_hands;
#[cfg(test)]
mod sign_in_tests;
#[cfg(test)]
mod view_tests;
mod welcome;
mod whole_chat;

pub use address::{Address, Reading};
pub use rows::note_width;
pub use view::{Beginning, ChatTabEvent, ChatTabView};

use warpui::elements::{ConstrainedBox, Element};

use crate::theme::Theme;

/// Everywhere but in the web viewer, which has no computer to run agents on.
pub const fn enabled() -> bool {
    cfg!(not(target_family = "wasm"))
}

/// `agent`'s own icon.
pub(crate) fn agent_icon(agent: &str, theme: &Theme, size: f32) -> Box<dyn Element> {
    use crate::workspace::AgentImage;
    use warpui::elements::Image;
    use warpui_core::assets::asset_cache::AssetSource;
    use warpui_core::image_cache::CacheOption;
    let source = match crate::workspace::builtin_image_for_cli(agent, theme.is_dark) {
        Some(AgentImage::Bundled(path)) => AssetSource::Bundled { path },
        Some(AgentImage::File(path)) => AssetSource::LocalFile { path },
        None => {
            return crate::icons::render_icon(crate::icons::AppIcon::Agent, theme.sub_text(), size)
        }
    };
    ConstrainedBox::new(Image::new(source, CacheOption::BySize).contain().finish())
        .with_width(size)
        .with_height(size)
        .finish()
}
