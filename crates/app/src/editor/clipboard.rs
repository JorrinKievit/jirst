//! Copying and pasting with formatting, also to and from other programs.

use std::collections::HashMap;

use gpui_kit::{App, ClipboardEntry, ClipboardItem, EntityId, Global};
use jirst_core::editor::Copied;

use super::RichTextEvent;

/// What was copied last in Jirst itself. Pasting it gives exactly the same back.
pub struct LastCopied {
    pub copied: Copied,
    /// Where it was copied, because pictures can't go to another work item.
    pub editor: EntityId,
    pub item: Option<String>,
    /// The attachments of its pictures, by the id that they have in the text.
    pub attachments: HashMap<String, String>,
}

impl Global for LastCopied {}

/// Windows writes line ends in its own way.
pub fn same_text(a: &str, b: &str) -> bool {
    a.lines().eq(b.lines())
}

/// GPUI only knows plain text. Tests keep to that, so they never touch the real clipboard.
pub fn write(plain: &str, html: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(plain.into()));
    // On Linux what was copied is gone with the `Clipboard`, the plain text too.
    #[cfg(not(any(test, target_os = "linux")))]
    if let Ok(mut clipboard) = arboard::Clipboard::new() {
        // Without it, other programs still get the plain text.
        let _ = clipboard.set_html(html, Some(plain));
    }
    #[cfg(any(test, target_os = "linux"))]
    let _ = html;
}

/// The files or the picture to paste. A program such as Word gives a picture of its text too, and
/// then the text is what people want.
pub fn files(cx: &App) -> Option<RichTextEvent> {
    let item = cx.read_from_clipboard()?;
    let is_text = |it: &ClipboardEntry| matches!(it, ClipboardEntry::String(it) if !it.text.trim().is_empty());
    let has_text = item.entries().iter().any(is_text);
    let mut picture = None;
    for entry in item.into_entries() {
        match entry {
            // Their names can be there as text.
            ClipboardEntry::ExternalPaths(files) if !files.paths().is_empty() => {
                return Some(RichTextEvent::Files(files.paths().to_vec()));
            }
            ClipboardEntry::Image(image) if !has_text => picture = Some(image),
            _ => {}
        }
    }
    picture.map(RichTextEvent::Picture)
}

/// The text, and its html when the program it came from gave that.
pub fn read(cx: &App) -> (String, Option<String>) {
    let plain = cx.read_from_clipboard().and_then(|item| item.text());
    #[cfg(not(test))]
    let html = arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.get().html())
        .ok();
    #[cfg(test)]
    let html = None;
    (plain.unwrap_or_default(), html)
}
