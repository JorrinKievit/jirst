//! Copying and pasting with formatting, also to and from other programs.

use gpui_kit::{App, ClipboardItem, Global};
use jirst_core::editor::Copied;

/// What was copied last in Jirst itself. Pasting it gives exactly the same back.
pub struct LastCopied(pub Copied);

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
