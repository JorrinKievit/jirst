//! What an open editor needs of the copy: where it starts, and what becomes of its text when it is
//! stored, published or thrown away. The screen gives the letters, and keeps one [`Writing`] for as
//! long as it is open.
//!
//! Someone types on while a text is being stored, and sync has the layers follow in the meantime.
//! So what comes back is only an offer: the editor says with [`Writing::took`] that it has it. Until
//! then the next text counts as written on the one that was stored last.

use chrono::{DateTime, Utc};
use serde_json::Value;

use super::{
    Kind, Layer, LayerKind, Life, Store, Text,
    edits::NotNow,
    layers::{self, close, editor, follow},
    merge::Merge,
};
use crate::{edits::is_new, store::StoreError};

/// A text that is larger opens for reading only.
pub const MOST_BYTES: usize = 2_000_000;

/// The open editor of one page.
pub struct Writing {
    content: u64,
    /// What the letters of the editor were typed on. `None` for the first text of a new page.
    on: Option<Text>,
    /// The same for the text that was offered.
    offered: Option<Text>,
    /// The draft is only what this editor typed in a live doc and couldn't send yet, such as
    /// without a title. So that goes by itself.
    pub(super) is_own: bool,
    pub(super) sends: bool,
}

/// Where the editor starts, or goes on.
pub struct Opened {
    pub text: Text,
    /// When this person changed it last, if they didn't publish that.
    pub draft: Option<DateTime<Utc>>,
}

/// What storing the text did.
#[derive(Default)]
pub struct Stored {
    /// Another text for the editor, because something came in. See [`Writing::took`].
    pub text: Option<Text>,
    /// Someone else changed the same place, so someone has to choose. See [`Store::conflict`].
    pub is_conflict: bool,
    /// There is something to publish.
    pub has_draft: bool,
    /// Of a live doc: there was a draft that this editor didn't leave, such as one that this person
    /// took back. It only goes when they say so, see [`Writing::sends`].
    pub is_back: bool,
    /// The comments that lost their place, by the id of their mark.
    pub lost: Vec<String>,
}

/// Why a text can't be edited here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CantEdit {
    /// It has none, such as a folder.
    NoText,
    /// The text isn't in the copy yet, or Confluence doesn't give it in a form that Jirst reads.
    NotHere,
    TooLarge,
    /// This person may only read it.
    ReadOnly,
    Archived,
    Trashed,
}

impl Store {
    /// Whether someone can edit this, by what the copy knows. Confluence has the last word.
    pub fn can_edit(&self, id: u64) -> Result<Result<(), CantEdit>, StoreError> {
        let Some(content) = self.content(id)? else {
            return Ok(Err(CantEdit::NotHere));
        };
        let may = content.operations.as_ref();
        let why = match content.status {
            _ if !matches!(content.kind, Kind::Page | Kind::Blog) => CantEdit::NoText,
            Life::Archived => CantEdit::Archived,
            Life::Trashed => CantEdit::Trashed,
            // Nobody has to allow a page that Confluence doesn't have.
            _ if !is_new(id) && may.is_some_and(|it| !it.iter().any(|it| it == "update")) => {
                CantEdit::ReadOnly
            }
            _ => match self.on_top(id)? {
                None => CantEdit::NotHere,
                Some(text) if is_too_large(&text.doc) => CantEdit::TooLarge,
                Some(_) => return Ok(Ok(())),
            },
        };
        Ok(Err(why))
    }

    /// The text that an editor would open with.
    pub(in crate::wiki) fn on_top(&self, id: u64) -> Result<Option<Text>, StoreError> {
        match self.layers(id)?.pop() {
            Some(top) => Ok(Some(top.text)),
            None => self.text(id),
        }
    }

    /// When this person changed the page last, if they didn't publish that.
    pub fn draft_of(&self, id: u64) -> Result<Option<DateTime<Utc>>, StoreError> {
        let all = self.layers(id)?;
        Ok(all.iter().rev().find(|it| is_mine(it)).map(|it| it.changed))
    }

    /// "Discard changes": the draft and the layer of the editor go. What waits to be published
    /// stays. Gives them back for [`Store::put_back`].
    pub fn discard(&mut self, content: u64) -> Result<Vec<Layer>, StoreError> {
        // An editor that opens on it again doesn't send it anyway, because it didn't write it.
        self.forget_taken_back(content)?;
        self.change_layers(content, |all, _| {
            let mut gone: Vec<Layer> = all.extract_if(.., |it| is_mine(it)).collect();
            // It is only there for what was above it. Alone it would be a draft again.
            while let Some(done) = all.pop_if(|it| it.kind == LayerKind::Done) {
                gone.insert(0, done);
            }
            gone
        })
    }

    /// Takes that back. `false` when someone wrote something else there by now.
    pub fn put_back(&mut self, content: u64, gone: Vec<Layer>) -> Result<bool, StoreError> {
        self.change_layers(content, |all, site| {
            if all.iter().any(is_mine) {
                return false;
            }
            all.extend(gone);
            follow(all, site);
            true
        })
    }
}

/// Not what waits to be published.
fn is_mine(layer: &Layer) -> bool {
    matches!(layer.kind, LayerKind::Draft | LayerKind::Editor)
}

fn is_too_large(doc: &Value) -> bool {
    /// Counts without keeping the text.
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, doc).is_err() || count.0 > MOST_BYTES
}

impl Writing {
    pub(super) fn content(&self) -> u64 {
        self.content
    }

    /// Opens on what this person wrote last: after a crash, or in a conflict, that is the text of
    /// the editor itself. `None` when the copy has no text of this page.
    pub fn open(store: &Store, content: u64) -> Result<Option<(Writing, Opened)>, StoreError> {
        let draft = store.draft_of(content)?;
        let (on, text) = match store.layers(content)?.pop() {
            Some(top) if top.kind == LayerKind::Editor => (top.on, top.text),
            Some(top) => (Some(top.text.clone()), top.text),
            None => match store.text(content)? {
                Some(site) => (Some(site.clone()), site),
                None => return Ok(None),
            },
        };
        let writing = Writing {
            content,
            on,
            offered: None,
            is_own: false,
            sends: false,
        };
        Ok(Some((writing, Opened { text, draft })))
    }

    /// Stores the text of the editor, and has it follow what came in.
    pub fn store(
        &mut self,
        store: &mut Store,
        text: &Text,
        now: DateTime<Utc>,
    ) -> Result<Stored, StoreError> {
        let (content, on) = (self.content, self.on.clone());
        // It wasn't taken, so what is typed since is about the text before it.
        self.offered = None;
        let layer = editor(content, on, text.clone(), now);
        let (stored, on) = store.change_layers(content, |all, site| {
            let followed = layers::store(all, site, layer);
            let top = all.last().cloned();
            let has_draft = all.iter().any(|it| it.kind == LayerKind::Draft);
            // Without a conflict the draft has all of it.
            close(all, site);
            let is_conflict = all.last().is_some_and(|it| it.kind == LayerKind::Editor);
            let (new, on) = top.map_or((None, None), |it| (Some(it.text), it.on));
            let stored = Stored {
                text: new.filter(|new| new.title != text.title || new.doc != text.doc),
                is_conflict: is_conflict || followed.conflict.is_some(),
                has_draft: has_draft || is_conflict,
                is_back: false,
                lost: followed.lost,
            };
            (stored, on)
        })?;
        match stored.text {
            None => self.on = on,
            Some(_) => {
                self.on = Some(text.clone());
                self.offered = on;
            }
        }
        Ok(stored)
    }

    /// The editor has the text that [`Writing::store`] gave, and nothing was typed in between.
    pub fn took(&mut self) {
        if let Some(on) = self.offered.take() {
            self.on = Some(on);
        }
    }

    /// Stores the text and publishes all of it, with a comment for the version that can be empty.
    /// What came in goes along, and is in `Stored` for an editor that stays open.
    pub fn publish(
        &mut self,
        store: &mut Store,
        text: &Text,
        message: &str,
        now: DateTime<Utc>,
    ) -> Result<(Stored, Result<i64, NotNow>), StoreError> {
        let stored = self.store(store, text, now)?;
        // Never the older draft in its place.
        let done = match stored.is_conflict {
            true => Err(NotNow::SolveFirst),
            false => store.publish(self.content, message, now)?,
        };
        Ok((stored, done))
    }

    /// Stores the text and solves the conflict of this page, see [`Store::solve`]. `false` when it
    /// is another question by now. The solved text is in `Stored`, for an editor to take like any
    /// other: what is typed meanwhile goes on top of it.
    pub fn solve(
        &mut self,
        store: &mut Store,
        text: &Text,
        answered: &Merge,
        now: DateTime<Utc>,
    ) -> Result<(Stored, bool), StoreError> {
        let had_none = store.draft_of(self.content)?.is_none();
        let mut stored = self.store(store, text, now)?;
        let Some(followed) = store.solve(self.content, answered)? else {
            return Ok((stored, false));
        };
        self.is_own |= had_none;
        store.change_layers(self.content, close)?;
        stored.lost.extend(followed.lost);
        stored.is_conflict = store.conflict(self.content)?.is_some();
        if let Some((solved, opened)) = Writing::open(store, self.content)? {
            let new = opened.text;
            stored.has_draft = opened.draft.is_some();
            stored.text = (new.title != text.title || new.doc != text.doc).then_some(new);
            match stored.text {
                None => (self.on, self.offered) = (solved.on, None),
                Some(_) => (self.on, self.offered) = (Some(text.clone()), solved.on),
            }
        }
        Ok((stored, true))
    }
}

#[cfg(test)]
mod tests;
