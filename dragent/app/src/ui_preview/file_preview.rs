//! Preview scenes for the look at an attached file.

use std::path::PathBuf;
use std::sync::Arc;

use warpui::elements::Element;

use crate::chat::file_preview::{columns, read, FilePreview};
use crate::chat::media::render_audio_tile;
use crate::theme::Theme;

const NOTES: &str = "# Sign-in notes\n\nThe page **reloads** when the session has expired:\n\n\
    1. `refresh()` returns early\n2. The guard sends it back\n\n> Fix the guard first.\n\n\
    ```rust\nfn refresh() -> bool {\n    false\n}\n```\n\n| Case | Result |\n| --- | --- |\n\
    | expired | loops |\n| fresh | fine |\n";
const PEOPLE: &str = "name,team,city,started,note\nAda,Platform,London,2021-03-01,\"Leads, for now\"\n\
    Grace,Compilers,New York,2019-11-12,\nLinus,Kernel,Portland,2020-06-30,A much longer note about what this person looks after and why it matters\n";
const SETTINGS: &str = r#"{"name":"acme-app","private":true,"scripts":{"test":"vitest","build":"vite build"},"ports":[3000,3001],"none":{},"limit":1.50}"#;

/// One page of words, written out by hand.
fn pdf() -> Vec<u8> {
    let drawn = "BT /F 28 Tf 60 700 Td (Quarterly report) Tj 0 -44 Td /F 13 Tf (Sign-ins are up by a third, and nothing broke.) Tj ET \
                 0.2 0.45 0.9 rg 60 420 90 180 re f 170 420 90 120 re f 280 420 90 210 re f";
    let mut out = String::from("%PDF-1.4\n");
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>>".to_string(),
        format!("<</Length {}>>stream\n{drawn}\nendstream", drawn.len()),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_string(),
    ];
    let mut places = Vec::new();
    for (at, object) in objects.iter().enumerate() {
        places.push(out.len());
        out += &format!("{} 0 obj{object}endobj\n", at + 1);
    }
    let list = out.len();
    out += "xref\n0 6\n0000000000 65535 f \n";
    for place in places {
        out += &format!("{place:010} 00000 n \n");
    }
    out += &format!("trailer<</Size 6/Root 1 0 R>>\nstartxref\n{list}\n%%EOF");
    out.into_bytes()
}

fn sample(kind: &str) -> PathBuf {
    let folder = std::env::temp_dir().join("dragent-file-preview-samples");
    let _ = std::fs::create_dir_all(&folder);
    let (name, bytes) = match kind {
        "markdown" => ("notes.md", NOTES.as_bytes().to_vec()),
        "table" => ("people.csv", PEOPLE.repeat(12).into_bytes()),
        "json" => ("package.json", SETTINGS.as_bytes().to_vec()),
        "pdf" => ("report.pdf", pdf()),
        "audio" => ("standup.mp3", vec![0; 1_300_000]),
        _ => return PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/chat/look.rs"),
    };
    let path = folder.join(name);
    let _ = std::fs::write(&path, bytes);
    path
}

impl super::Preview {
    pub(super) fn file_preview_scene(
        &self,
        kind: &'static str,
        dark: bool,
        window: (f32, f32),
    ) -> Box<dyn Element> {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let mut preview = FilePreview::new(sample(kind));
        if kind == "archive" {
            preview = FilePreview::new("/work/acme-app/release.zip".into());
            let entry = |name: &str, size, folder| read::Entry {
                name: name.into(),
                size,
                folder,
            };
            preview.landed(read::Preview {
                contents: read::Contents::Archive(Arc::new(vec![
                    entry("docs", 0, true),
                    entry("docs/guide.md", 18_240, false),
                    entry("src/main.rs", 1_204, false),
                    entry("web/index.html", 540, false),
                ])),
                note: None,
            });
        } else if let Some(shown) = read::read(&preview.path, columns(window.0)) {
            preview.landed(shown);
        }
        let quiet: crate::chat::media::Callback = Arc::new(|| {});
        let tile = (kind == "audio").then(|| {
            let (toggle, open) = (quiet.clone(), quiet);
            let size = Some(1_300_000);
            render_audio_tile(
                "standup.mp3",
                size,
                false,
                true,
                420.0,
                &theme,
                self.ui,
                toggle,
                open,
            )
        });
        preview.render(
            window,
            &theme,
            self.ui,
            self.code,
            tile,
            &(Arc::new(|_| {}) as _),
        )
    }
}
