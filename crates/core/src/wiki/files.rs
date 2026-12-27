//! The bytes of the files of pages. They are kept next to those of Jira, in
//! [`Files`](crate::files::Files), under a name of their own.

use super::{
    Asked, FileOf, Life, Store, WikiAsk,
    calls::files::{bytes, preview},
};
use crate::{files::Files, store::StoreError};

const START: &str = "wiki:";

/// What a file is called in [`Files`]. Each version has its own, so an old picture never shows for a
/// new one.
pub fn name_of(file: &FileOf) -> String {
    format!("{START}{}:{}:{}", file.page, file.id, file.version.number)
}

/// How the names of all files of a page start.
pub fn names_of_page(page: u64) -> String {
    format!("{START}{page}:")
}

/// The page in such a name.
fn page_in(name: &str) -> Option<u64> {
    name.strip_prefix(START)?.split(':').next()?.parse().ok()
}

/// Gets a file, or a picture of what is in it, from Confluence.
pub fn fetch(
    ask: &WikiAsk,
    file: &FileOf,
    status: Life,
    is_preview: bool,
) -> Result<Vec<u8>, Asked> {
    ask.ask(|client| match is_preview {
        true => preview(client, file),
        false => bytes(client, file, status == Life::Draft),
    })
}

/// Keeps a file, unless its page isn't in the copy: it left in the meantime, or it still has to come.
/// Then this gives `false`, because nothing would ever take the file away.
pub fn keep(
    files: &mut Files,
    store: &Store,
    file: &FileOf,
    is_preview: bool,
    bytes: &[u8],
) -> Result<bool, StoreError> {
    let name = name_of(file);
    files.put(&name, is_preview, bytes)?;
    // Only now, because whoever takes the page out cleans up after that.
    let is_here = store.content(file.page)?.is_some();
    if !is_here {
        files.forget(&name, |it| it == name)?;
    }
    Ok(is_here)
}

/// Removes the files of pages that aren't in the copy any more. `gone` are those that just left it.
/// While the first copy goes on, only they are known to be gone.
pub fn tidy(files: &mut Files, store: &Store, gone: &[u64]) -> Result<(), StoreError> {
    let is_copied = store.is_copied()?;
    let is_gone = |id| {
        // A page that can't be read isn't gone.
        (is_copied || gone.contains(&id)) && store.content(id).is_ok_and(|it| it.is_none())
    };
    files.forget(START, |name| page_in(name).is_none_or(is_gone))
}

#[cfg(test)]
mod tests;
