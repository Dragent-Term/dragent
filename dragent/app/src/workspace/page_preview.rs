//! Answers an agent that asks what its page looks like.

use warpui::ViewContext;

use super::view::WorkspaceView;
use crate::chat::pages::preview::{self, Preview};
use crate::cli::inbox::CliInbox;
use crate::cli::requests::Response;

/// The tallest picture an agent gets; the height it is told is the real one.
const TALLEST: f32 = 3_000.0;

impl WorkspaceView {
    pub(super) fn page_preview_for_cli(
        &mut self,
        request: String,
        html: &str,
        width: u32,
        ctx: &mut ViewContext<Self>,
    ) {
        let theme = self.theme;
        preview::draw(ctx, html, width as f32, TALLEST, &theme, move |_, drawn, _| {
            // Off the interface thread: packing a picture takes a moment.
            crate::bg::detach(move || {
                let answer = match drawn.and_then(|drawn| answer(drawn, width)) {
                    Ok(data) => Response::with_data(data),
                    Err(why) => Response::failed(why),
                };
                CliInbox::respond(&request, &answer);
            });
        });
    }
}

fn answer(drawn: Preview, width: u32) -> Result<serde_json::Value, String> {
    use base64::Engine;
    let png = preview::png(drawn.shot, width).ok_or("The page could not be pictured.")?;
    Ok(serde_json::json!({
        "picture": base64::engine::general_purpose::STANDARD.encode(png),
        "height": drawn.height,
        "errors": drawn.script_errors,
    }))
}
