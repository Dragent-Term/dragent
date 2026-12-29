//! Pictures copied out of a reply: a table or a diagram, drawn in the
//! background and put on the clipboard when it is ready.

use dragent_viewer::terminal::render::markdown_picture::{CopyImageRequest, COPY_IMAGE_ACTION};
use warpui::{AppContext, Entity, SingletonEntity};
use warpui_core::clipboard::{ClipboardContent, ImageData};

struct PictureCopies;

impl Entity for PictureCopies {
    type Event = ();
}

impl SingletonEntity for PictureCopies {}

pub(super) fn register(ctx: &mut AppContext) {
    ctx.add_singleton_model(|_| PictureCopies);
    ctx.add_global_action(COPY_IMAGE_ACTION, |request: &CopyImageRequest, ctx: &mut AppContext| {
        let request = request.clone();
        PictureCopies::handle(ctx).update(ctx, |_, ctx| {
            let picture = request.picture();
            ctx.spawn(async move { picture() }, move |_, drawn, ctx| match drawn {
                Ok(png) => ctx.clipboard().write(ClipboardContent {
                    plain_text: String::new(),
                    paths: None,
                    html: None,
                    images: Some(vec![ImageData {
                        data: png,
                        mime_type: "image/png".into(),
                        filename: None,
                    }]),
                }),
                Err(error) => {
                    log::warn!("a picture was not copied: {error}");
                    request.failed();
                }
            });
        });
    });
}
