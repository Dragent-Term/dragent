//! Files sent with a message: images go in as each protocol takes them, any
//! other file is named by its path in the text.

use std::path::{Path, PathBuf};

use base64::Engine;
use serde_json::{json, Value};

use crate::rpc::RpcError;

/// A larger image is named instead, for the agent to open and shrink itself.
const INLINE_IMAGE: u64 = 3_750_000;

fn media_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => return None,
        },
    )
}

/// `text` followed by the paths of the files that aren't sent as images.
fn naming(text: &str, others: &[&PathBuf]) -> String {
    if others.is_empty() {
        return text.to_string();
    }
    let list: Vec<String> = others.iter().map(|p| p.display().to_string()).collect();
    let gap = if text.is_empty() { "" } else { "\n\n" };
    format!("{text}{gap}Attached files:\n{}", list.join("\n"))
}

/// The content of an ACP prompt. `images`: the agent takes them.
pub(crate) fn acp_content(text: &str, files: &[PathBuf], images: bool) -> Result<Value, RpcError> {
    let blocks = claude_content(text, if images { files } else { &[] })?;
    let blocks: Vec<Value> = blocks
        .into_iter()
        .map(|block| match block.get("source") {
            Some(source) => json!({"type": "image", "mimeType": source["media_type"], "data": source["data"]}),
            None => block,
        })
        .collect();
    if images || files.is_empty() {
        return Ok(json!(blocks));
    }
    Ok(json!([{"type": "text", "text": naming(text, &files.iter().collect::<Vec<_>>())}]))
}

/// The content blocks of a Claude Code user message. Reads the images.
pub(crate) fn claude_content(text: &str, files: &[PathBuf]) -> Result<Vec<Value>, RpcError> {
    let mut images = Vec::new();
    let mut others = Vec::new();
    for path in files {
        let unreadable =
            |e: std::io::Error| RpcError::other(format!("Couldn't read {}: {e}", path.display()));
        match media_type(path) {
            Some(media) if std::fs::metadata(path).map_err(unreadable)?.len() <= INLINE_IMAGE => {
                let data = base64::engine::general_purpose::STANDARD
                    .encode(std::fs::read(path).map_err(unreadable)?);
                images.push(json!({"type": "image", "source": {"type": "base64", "media_type": media, "data": data}}));
            }
            _ => others.push(path),
        }
    }
    let text = naming(text, &others);
    let mut content = Vec::new();
    if !text.is_empty() || images.is_empty() {
        content.push(json!({"type": "text", "text": text}));
    }
    content.extend(images);
    Ok(content)
}

/// The input items of a Codex turn.
pub(crate) fn codex_input(text: &str, files: &[PathBuf]) -> Vec<Value> {
    let (images, others): (Vec<&PathBuf>, Vec<&PathBuf>) =
        files.iter().partition(|p| media_type(p).is_some());
    let text = naming(text, &others);
    let mut input = Vec::new();
    if !text.is_empty() || images.is_empty() {
        input.push(json!({"type": "text", "text": text, "text_elements": []}));
    }
    input.extend(
        images
            .into_iter()
            .map(|p| json!({"type": "localImage", "path": p})),
    );
    input
}
