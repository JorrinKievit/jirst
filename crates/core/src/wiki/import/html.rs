//! A page from html, also as Confluence exports it.

use super::{ImportError, Lost, Page, title};
use crate::{adf, editor};

pub(super) fn page(name: &str, html: &str) -> Result<Page, ImportError> {
    let mut file = editor::from_html_file(html).ok_or(ImportError::LongText)?;
    let mut lost = Lost::default();
    add_tags(&file.lost, &mut lost);
    let own = file.title.filter(|title| !title.is_empty());
    let title = match own {
        Some(own) => {
            // Most pages have their title once more above the text.
            let is_twice = file.blocks.first().is_some_and(|block| {
                adf::kind(block) == "heading" && adf::plain(block).trim() == own
            });
            if is_twice {
                file.blocks.remove(0);
            }
            super::short(&own)
        }
        None => title(&mut file.blocks, super::file_title(name)),
    };
    Ok(Page {
        name: name.into(),
        title,
        blocks: file.blocks,
        lost,
        links: file.links,
        above: file.above,
        index: file.index,
    })
}

/// What of a html file has no place in a page.
pub(super) fn add_tags(tags: &[String], lost: &mut Lost) {
    for tag in tags {
        let (one, more) = match &**tag {
            "svg" | "canvas" => ("drawing", "drawings"),
            "math" => ("equation", "equations"),
            "video" => ("video", "videos"),
            "audio" => ("sound", "sounds"),
            "iframe" => ("embedded page", "embedded pages"),
            "table" => (super::docx::INNER_TABLE, super::docx::INNER_TABLES),
            "input" | "select" | "textarea" => ("field of a form", "fields of a form"),
            _ => ("embedded file", "embedded files"),
        };
        lost.add(one, more);
    }
}
