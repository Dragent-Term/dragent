//! The search results page, found in a real file whose first line is as long
//! as the generated file that once froze it (443,612 characters, 44 matches).

use std::sync::OnceLock;

use warpui::elements::Element;
use warpui::fonts::FamilyId;
use warpui::EntityId;

use crate::theme::Theme;
use crate::workspace::project_sidebar::render_project_search_multi;
use crate::workspace::search_panel::{run_search, SearchOptions, SearchResults};

fn found() -> &'static SearchResults {
    static FOUND: OnceLock<SearchResults> = OnceLock::new();
    FOUND.get_or_init(|| {
        let folder = std::env::temp_dir().join(format!("dragent-search-page-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&folder);
        let line = format!("export const A='{}dfd", "Q29kZSBpcyBwb2V0cnkh+/".repeat(458)).repeat(44);
        let _ = std::fs::write(folder.join("asset.generated.ts"), line);
        let short = "const dfd = await load();\n".repeat(6);
        let _ = std::fs::write(folder.join("main.ts"), short);
        let found = run_search(&folder, "dfd", "", "", SearchOptions::default());
        let _ = std::fs::remove_dir_all(&folder);
        found
    })
}

pub fn preview(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let id = EntityId::from_usize(1);
    render_project_search_multi(
        found(),
        std::path::Path::new("/project"),
        Default::default(),
        Default::default(),
        id,
        id,
        &Default::default(),
        None,
        ui,
        crate::fonts::code_role(ui),
        theme,
    )
}
