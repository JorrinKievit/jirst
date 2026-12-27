//! What this person wrote on a page and Confluence doesn't have. Each text lies on the one it was
//! written on, from the bottom up: the version of the site, the publishes that wait, the draft and
//! the open editor. Only [`follow`] moves them, and having another `on` than what is below is the
//! conflict. Nothing else is stored about it.
//!
//! `site` is always the text that the local copy has, `None` when it has none.

mod kept;

use chrono::{DateTime, Utc};
use rusqlite::Transaction;
use serde_json::json;

pub use self::kept::{Answer, kept};
use super::{
    Layer, LayerKind, Store, Text,
    edits::new_drafts::name_new,
    merge::{Merge, merge},
    publish::fetched_for,
    store::{fill_in, layers, put_layers, read_text, real_id},
};
use crate::{adf::same, edits::is_new, store::StoreError};

/// What [`follow`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Followed {
    /// The layer where it stopped, because someone has to choose. See [`question`].
    pub conflict: Option<usize>,
    /// The open editor has another text now, also when that is only a comment or an attribute. Its
    /// steps back have to start again then: they would take out what came in.
    pub is_editor_changed: bool,
    /// The comments that lost their place, by the id of their mark.
    pub lost: Vec<String>,
}

impl Followed {
    /// What the next round did.
    fn add(&mut self, next: Followed) {
        self.conflict = next.conflict;
        self.is_editor_changed |= next.is_editor_changed;
        for id in next.lost {
            if !self.lost.contains(&id) {
                self.lost.push(id);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The layer above was written on something else than this one, so that comes first.
    SolveFirst,
    /// There is no such publish, or it has arrived.
    NotWaiting,
}

fn is_equal(a: &Text, b: &Text) -> bool {
    a.title == b.title && a.doc == b.doc
}

fn is_same(a: &Text, b: &Text) -> bool {
    a.title == b.title && same(&a.doc, &b.doc)
}

/// Below the first text of a new page.
pub(super) fn nothing() -> Text {
    Text {
        title: String::new(),
        doc: json!({"type": "doc", "version": 1, "content": []}),
        version: None,
    }
}

/// The text that a layer lies on. Without a text in the copy that is what it was written on, since
/// then nothing is known to be different.
fn below<'a>(all: &'a [Layer], at: usize, site: Option<&'a Text>) -> Option<&'a Text> {
    match at.checked_sub(1) {
        Some(under) => all.get(under).map(|it| &it.text),
        None => site.or_else(|| all.first()?.on.as_ref()),
    }
}

fn lies_on(layer: &Layer, below: Option<&Text>) -> bool {
    match (&layer.on, below) {
        (Some(on), Some(below)) => is_equal(on, below),
        (None, None) => true,
        _ => false,
    }
}

fn merge_onto(layer: &Layer, below: &Text) -> Merge {
    merge(layer.on.as_ref().unwrap_or(&nothing()), &layer.text, below)
}

/// Moves every layer onto what is below it now, from the bottom up, and stops at a conflict. That
/// layer and those above it stay as they are.
///
/// Not while a publish is being sent: what is below that one may only change with [`arrived`].
pub fn follow(all: &mut Vec<Layer>, site: Option<&Text>) -> Followed {
    let mut out = Followed::default();
    let mut at = 0;
    while at < all.len() {
        if all[at].kind == LayerKind::Done {
            // Typing can solve a conflict too, so what is above it is tried again each time.
            if let [done, above, ..] = &mut all[at..]
                && !lies_on(above, Some(&done.text))
            {
                let merged = merge_onto(above, &done.text);
                if !merged.both.is_empty() {
                    out.conflict = Some(at + 1);
                    break;
                }
                take(above, &merged, &mut out);
            }
            put_done_away(all, at);
            continue;
        }
        let below = below(all, at, site).cloned();
        if let Some(below) = &below
            && !lies_on(&all[at], Some(below))
        {
            let merged = merge_onto(&all[at], below);
            if !merged.both.is_empty() {
                out.conflict = Some(at);
                break;
            }
            take(&mut all[at], &merged, &mut out);
        }
        all[at].on = below;
        let is_same_as_below = all[at]
            .on
            .as_ref()
            .is_some_and(|on| is_same(on, &all[at].text));
        if all[at].kind == LayerKind::Draft && is_same_as_below {
            all.remove(at);
        } else {
            at += 1;
        }
    }
    out
}

/// Gives a layer the text of a merge.
fn take(layer: &mut Layer, merged: &Merge, out: &mut Followed) {
    for id in merged.lost() {
        if !out.lost.contains(&id) {
            out.lost.push(id);
        }
    }
    let text = merged.text();
    // What Confluence writes in another way is no reason to touch an open editor.
    if !is_same(&text, &layer.text) {
        layer.text = text;
        out.is_editor_changed |= layer.kind == LayerKind::Editor;
    }
}

/// Takes away a publish that arrived. What is above it, written on that text, hears what arrived.
fn put_done_away(all: &mut Vec<Layer>, at: usize) {
    match all.get(at + 1) {
        // Nothing above it any more, so what didn't arrive is the draft.
        None => all[at].kind = LayerKind::Draft,
        Some(_) => {
            let done = all.remove(at);
            all[at].on = done.on;
        }
    }
}

/// The first layer in conflict, with its questions. They are only about the words of that layer.
pub fn question(all: &[Layer], site: Option<&Text>) -> Option<(usize, Merge)> {
    all.iter().enumerate().find_map(|(at, layer)| {
        // What is below one that arrived may be anything.
        if layer.kind == LayerKind::Done {
            return None;
        }
        let below = below(all, at, site)?;
        if lies_on(layer, Some(below)) {
            return None;
        }
        Some((at, merge_onto(layer, below))).filter(|(_, it)| !it.both.is_empty())
    })
}

/// Solves the first conflict with a [`question`] in which every place has an answer. `None` when
/// something changed since it was asked, or a place has no answer. Then nothing changes, and it
/// has to be asked again.
pub fn answer(all: &mut Vec<Layer>, site: Option<&Text>, answered: &Merge) -> Option<Followed> {
    let (at, mut now) = question(all, site)?;
    let is_same_question = now.both.len() == answered.both.len()
        && now
            .both
            .iter()
            .zip(&answered.both)
            .all(|(now, it)| now.asks_like(it));
    if !is_same_question || !answered.is_answered() {
        return None;
    }
    now.answer_as(answered);
    let on = below(all, at, site).cloned();
    let mut out = Followed::default();
    take(&mut all[at], &now, &mut out);
    all[at].on = on;
    out.add(follow(all, site));
    Some(out)
}

/// Stores the open editor: its layer always, and the draft only when the editor has seen what is
/// in that. `on` is the text that the editor stored or took last, so what came in meanwhile
/// goes into its text. The layer on top has that text afterwards.
pub fn store(all: &mut Vec<Layer>, site: Option<&Text>, editor: Layer) -> Followed {
    all.retain(|it| it.kind != LayerKind::Editor);
    all.push(Layer {
        kind: LayerKind::Editor,
        ..editor
    });
    let mut out = follow(all, site);
    let Some(mut editor) = all.pop() else {
        return out;
    };
    let place = all.len();
    if lies_on(&editor, below(all, place, site.or(editor.on.as_ref()))) {
        let has_draft = all.last().is_some_and(|it| it.kind == LayerKind::Draft);
        match all.last_mut() {
            Some(draft) if has_draft => {
                if !is_equal(&draft.text, &editor.text) {
                    draft.text = editor.text.clone();
                    draft.changed = editor.changed;
                }
                // Everything was taken back.
                if draft
                    .on
                    .as_ref()
                    .is_some_and(|on| is_equal(on, &draft.text))
                {
                    all.pop();
                }
            }
            _ if editor
                .on
                .as_ref()
                .is_some_and(|on| is_same(on, &editor.text)) => {}
            _ => all.push(Layer {
                kind: LayerKind::Draft,
                ..editor.clone()
            }),
        }
        if all.len() > place || has_draft {
            editor.on = Some(editor.text.clone());
        }
    }
    all.push(editor);
    // What was typed can have solved a conflict of the draft.
    if out.conflict.is_some() {
        let next = follow(all, site);
        out.add(next);
    }
    out
}

/// Takes the layer of the editor away, with its text in the draft. One in conflict stays, and the
/// editor opens on it again.
pub fn close(all: &mut Vec<Layer>, site: Option<&Text>) {
    let Some(editor) = all.pop_if(|it| it.kind == LayerKind::Editor) else {
        return;
    };
    // After a crash, or when Confluence dropped something, only this layer has all of it.
    store(all, site, editor);
    let at = all.len() - 1;
    if lies_on(&all[at], below(all, at, site)) {
        all.pop();
    }
}

/// Removes a publish that waits, for "Cancel" and when a later one replaces it. What it had is in
/// the layer above it, or else it is the draft again. Not for one that is being sent: these layers
/// don't know that.
pub fn take_out(all: &mut Vec<Layer>, at: usize) -> Result<(), Refused> {
    let waits = all.get(at).is_some_and(|it| it.kind == LayerKind::Publish);
    if !waits {
        return Err(Refused::NotWaiting);
    }
    match all.get(at + 1) {
        None => all[at].kind = LayerKind::Draft,
        Some(above) if !lies_on(above, Some(&all[at].text)) => return Err(Refused::SolveFirst),
        // Otherwise the page would have an editor and no draft.
        Some(above) if above.kind == LayerKind::Editor => all[at].kind = LayerKind::Draft,
        Some(_) => {
            let out = all.remove(at);
            all[at].on = out.on;
        }
    }
    Ok(())
}

/// The lowest publish arrived as the version `made`: the one that this request made, never the
/// newest one. That comes after it, with [`follow`].
pub fn arrived(all: &mut Vec<Layer>, made: &Text, answer: Answer) -> Result<Followed, Refused> {
    let waits = all.first().is_some_and(|it| it.kind == LayerKind::Publish);
    if !waits {
        return Err(Refused::NotWaiting);
    }
    let sent = &all[0];
    let kept = kept(
        sent.on.as_ref().unwrap_or(&nothing()),
        &sent.text,
        made,
        answer,
    );
    let is_whole = is_same(&kept, &sent.text);
    // An editor in conflict lies on another draft than there is, and the publish isn't that.
    let is_clear = all
        .get(1)
        .is_none_or(|above| lies_on(above, Some(&sent.text)));
    match (is_whole, is_clear) {
        (true, true) => {
            let sent = all.remove(0);
            if let Some(above) = all.first_mut() {
                above.on = Some(sent.text);
            }
        }
        (true, false) => drop(all.remove(0)),
        (false, _) => {
            // `follow` gives what is above it the new `on`, or makes it the draft.
            all[0].kind = LayerKind::Done;
            all[0].on = Some(kept);
        }
    }
    Ok(follow(all, Some(made)))
}

impl Store {
    /// Stores the letters of the open editor, see [`store`]. `on` is the text that it stored or
    /// took last. Both can still have the marks of files that Confluence has by now.
    pub fn store_editor(
        &mut self,
        content: u64,
        mut on: Option<Text>,
        mut text: Text,
        now: DateTime<Utc>,
    ) -> Result<Followed, StoreError> {
        let change = self.change()?;
        let id = real_id(&change, content)?;
        for it in on.iter_mut().chain([&mut text]) {
            fill_in(&change, id, &mut it.doc)?;
        }
        let editor = editor(id, on, text, now);
        let out = change_layers(&change, id, |all, site| store(all, site, editor))?;
        change.commit()?;
        Ok(out)
    }

    /// Changes the layers of a page in one transaction, with the text that the copy has then.
    pub fn change_layers<T>(
        &mut self,
        content: u64,
        act: impl FnOnce(&mut Vec<Layer>, Option<&Text>) -> T,
    ) -> Result<T, StoreError> {
        let change = self.change()?;
        let out = change_layers(&change, content, act)?;
        change.commit()?;
        Ok(out)
    }
}

pub(crate) fn change_layers<T>(
    change: &Transaction,
    content: u64,
    act: impl FnOnce(&mut Vec<Layer>, Option<&Text>) -> T,
) -> Result<T, StoreError> {
    let old = layers(change, content)?;
    // Nothing moves below a publish that is under way.
    let site = match fetched_for(change, content)? {
        Some(fetched) => Some(fetched),
        None => read_text(change, content)?,
    };
    let mut new = old.clone();
    let out = act(&mut new, site.as_ref());
    if new != old {
        put_layers(change, content, &new)?;
        let id = real_id(change, content)?;
        if is_new(id) {
            name_new(change, id)?;
        }
    }
    Ok(out)
}

/// The layer of an editor, for [`store`].
pub fn editor(content: u64, on: Option<Text>, text: Text, now: DateTime<Utc>) -> Layer {
    Layer {
        content,
        kind: LayerKind::Editor,
        on,
        text,
        changed: now,
    }
}

#[cfg(test)]
mod tests;
