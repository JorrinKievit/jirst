//! The texts, also those that changed later, and what someone looks at. The lists of the first copy
//! are the same as those of a comparison.

use std::collections::VecDeque;

use super::{Halt, Part, WikiEvent, WikiSyncer, on_site};
use crate::wiki::{
    Asked, Kind,
    calls::{
        comments,
        content::text,
        lists::{by_id, plural, read},
        people, spaces,
    },
};

/// Texts per request. The new API reads that many of them in 0.2 seconds.
pub(super) const BATCH: usize = 100;
/// The most people in one question.
const PEOPLE: usize = 200;

impl WikiSyncer {
    /// Gets the next texts that are missing.
    pub(super) fn fetch_texts(&mut self) -> Result<(), Halt> {
        if std::mem::take(&mut self.texts_changed) {
            self.texts = self.missing_texts()?;
        }
        let count = self.batch.min(self.texts.len());
        if count == 0 {
            return self.tell_progress();
        }
        let wanted: Vec<_> = self.texts.iter().take(count).copied().collect();
        let (mut contents, mut texts) = (Vec::new(), Vec::new());
        for kind in [Kind::Page, Kind::Blog] {
            let ids = wanted.iter().filter(|it| it.1 == kind).map(|it| it.0);
            let ids: Vec<u64> = ids.collect();
            let Some(plural) = plural(kind).filter(|_| !ids.is_empty()) else {
                continue;
            };
            let answer = match self.part(&by_id(plural, &ids, true)) {
                Err(Halt::Asked(why)) if why != Asked::SignIn => {
                    self.check_sign_in()?;
                    // Confluence can be reached, so it is one of these that it can't give.
                    if count == 1 {
                        break;
                    }
                    self.batch = (count / 4).max(1);
                    return Err(why.into());
                }
                answer => answer?,
            };
            for it in &answer.items {
                if let Some(content) = read(kind, it) {
                    texts.extend(text(it, &content).map(|text| (content.id, text)));
                    contents.push(content);
                }
            }
        }
        self.put(&contents)?;
        let stored = self.take_texts(&texts)?;
        self.texts.drain(..count);
        for (id, _, version) in wanted {
            if !stored.contains(&id) {
                self.no_text.insert(id, version);
            }
        }
        self.batch = (self.batch * 2).min(BATCH);
        self.tell_changed(stored.into_iter().collect());
        self.tell_progress()
    }

    fn missing_texts(&mut self) -> Result<VecDeque<(u64, Kind, crate::wiki::Version)>, Halt> {
        let mut all = self.store.texts_missing()?;
        all.retain(|(id, _, version)| self.no_text.get(id) != Some(version));
        Ok(all.into())
    }

    /// Until the first copy has every text.
    fn tell_progress(&mut self) -> Result<(), Halt> {
        if self.store.texts_complete()? {
            return Ok(());
        }
        if self.texts.is_empty() && !self.texts_changed && self.store.is_copied()? {
            self.store.set_texts_complete()?;
        }
        let texts = self.store.count_texts()?;
        let of = texts + self.texts.len() as u64;
        self.way.tell(WikiEvent::Progress { texts, of });
        Ok(())
    }

    /// Gets what someone looks at, with everything around it.
    pub(super) fn fetch_open(&mut self) -> Result<(), Halt> {
        // A screen can still have the temporary id of a page that is there by now.
        let open = self.open.map(|it| self.store.real_id(it)).transpose()?;
        self.open = open;
        // One that Confluence doesn't have yet has nothing newer there.
        let Some(id) = on_site(self.open) else {
            return Ok(());
        };
        let known = self.store.known_kind(id)?;
        let found = match self.ask_one(known, id) {
            Err(Halt::Asked(Asked::Gone | Asked::NotAllowed)) => None,
            answer => answer?,
        };
        let Some((content, text)) = found else {
            self.check_sign_in()?;
            let space = self.store.space_of(id)?;
            return self.remove(vec![id], space.into_iter().collect());
        };
        let (kind, space) = (content.kind, content.space);
        self.put(&[content])?;
        self.knows_extras(id);
        self.take_texts(&text.map(|it| (id, it)).into_iter().collect::<Vec<_>>())?;
        self.no_text.remove(&id);
        // Who can see it comes from search.
        self.ask_extras(id);
        self.wake(Part::Extras);
        if self.store.space(space)?.is_none() {
            self.want_details(space);
        }
        // The text shows before the comments are there.
        self.way.tell(WikiEvent::Changed(vec![id]));
        if kind == Kind::Database {
            self.look_into(id, true);
        }
        self.fetch_comments_of(id, kind)
    }

    pub(in crate::wiki) fn fetch_comments_of(&mut self, page: u64, kind: Kind) -> Result<(), Halt> {
        if !matches!(kind, Kind::Page | Kind::Blog) {
            return Ok(());
        }
        let mut found = self.ask(|client| comments::of_page(client, kind, page))?;
        let old = self.store.comments(page)?;
        // An answer comes with the changes, as soon as all of them were read once, and the first
        // comment is here.
        let has_all = self.has_all_comments()?;
        for first in found.clone() {
            if !has_all || old.iter().all(|it| it.id != first.id) {
                let is_inline = first.about.is_some();
                let more = self.ask(|client| comments::answers(client, first.id, is_inline))?;
                found.extend(more);
            }
        }
        let is_gone = |id: u64| found.iter().all(|it| it.id != id);
        let gone = old
            .iter()
            .filter(|it| it.parent.is_none() && is_gone(it.id));
        let gone: Vec<u64> = gone.map(|it| it.id).collect();
        self.put_comments(&found)?;
        if !gone.is_empty() {
            self.check_sign_in()?;
            self.store.remove_comments(&gone)?;
        }
        let is_first = !self.store.knows_comments(page)?;
        self.store.comments_are_read(page)?;
        let now = self.store.comments(page)?;
        if now != old || is_first {
            self.way.tell(WikiEvent::Changed(vec![page]));
        }
        if !found.is_empty() {
            let likes = self.ask(|client| comments::likes(client, page))?;
            self.store.put_comment_likes(&likes)?;
            if self.store.comments(page)? != now {
                self.way.tell(WikiEvent::Changed(vec![page]));
            }
        }
        Ok(())
    }

    /// Asks for the names of people that came along with something.
    pub(super) fn fetch_names(&mut self) -> Result<(), Halt> {
        while !self.unnamed.is_empty() {
            let ids: Vec<String> = self.unnamed.iter().take(PEOPLE).cloned().collect();
            let accounts = self.ask(|client| people::accounts(client, &ids))?;
            self.store.put_accounts(&accounts)?;
            for id in ids {
                self.unnamed.remove(&id);
                self.named.insert(id);
            }
            self.way.tell(WikiEvent::People);
        }
        Ok(())
    }

    /// Has the categories and rights of a space come next.
    pub(in crate::wiki) fn want_details(&mut self, space: u64) {
        self.details.retain(|it| *it != space);
        self.details.push_front(space);
        self.wake(Part::Details);
    }

    pub(super) fn fetch_details(&mut self) -> Result<(), Halt> {
        let Some(id) = self.details.front().copied() else {
            return Ok(());
        };
        let space = match self.ask(|client| spaces::one(client, id)) {
            // The next comparison finds that it's gone. One that Confluence can't give must not
            // keep the others away.
            Err(Halt::Asked(why)) if why != Asked::SignIn => {
                self.check_sign_in()?;
                self.details.pop_front();
                return Ok(());
            }
            answer => answer?,
        };
        self.details.retain(|it| *it != id);
        if !self.store.put_spaces(&[space])?.is_empty() {
            self.way.tell(WikiEvent::Spaces);
        }
        Ok(())
    }
}
