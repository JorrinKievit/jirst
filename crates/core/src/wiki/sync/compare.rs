//! Compares whole lists without texts. That is the only way to see that something moved, was
//! renamed, archived or removed, or that this person can't see it any more.

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use super::{HOUR, Halt, Part, WikiEvent, WikiSyncer, agreed};
use crate::notices::NoticeStore;
use crate::wiki::{
    Asked, Content, Kind,
    calls::{
        files, id_in,
        lists::{all, by_id, others, plural, read, read_old},
        spaces, text_in,
    },
    store::Known,
};

/// How many times in a row it asks for something in the tree that search says is different.
const CLOSER: usize = 50;

impl WikiSyncer {
    /// Compares only the space that someone looks at.
    pub(super) fn compare_watched(&mut self) -> Result<(), Halt> {
        let Some(space) = self.watched else {
            return Ok(());
        };
        self.want_details(space);
        self.compare(Some(space))
    }

    /// Makes the copy the same as the lists of the site, or of one space.
    pub(super) fn compare(&mut self, only: Option<u64>) -> Result<(), Halt> {
        let known = self.store.known(only)?;
        let mut spaces_gone = Vec::new();
        let mut key = None;
        match only {
            None => match self.compare_spaces()? {
                Some(gone) => spaces_gone = gone,
                None => return self.lose_access(known),
            },
            Some(space) => {
                // Without it, search can't look in this space only.
                let Some(space) = self.store.space(space)? else {
                    return Ok(());
                };
                key = Some(space.key);
            }
        }
        let mut there = HashSet::new();
        for kind in [Kind::Page, Kind::Blog] {
            let mut next = plural(kind).map(|it| all(it, only));
            while let Some(at) = next {
                self.breathe()?;
                let answer = self.part(&at)?;
                there.extend(ids(&answer.items)?);
                let all: Vec<_> = answer
                    .items
                    .iter()
                    .filter_map(|it| read(kind, it))
                    .collect();
                self.put(&all)?;
                next = answer.next;
            }
        }
        let mut next = Some(others(key.as_deref()));
        let mut closer = CLOSER;
        while let Some(at) = next {
            self.breathe()?;
            let answer = self.part(&at)?;
            there.extend(ids(&answer.items)?);
            let all = answer.items.iter().filter_map(read_old).collect();
            let all = self.look_closer(all, &mut closer)?;
            self.put(&all)?;
            next = answer.next;
        }
        self.check_sign_in()?;

        let missing = known.iter().filter(|(id, _)| !there.contains(*id));
        let missing: Vec<(u64, Known)> = missing.map(|(id, it)| (*id, *it)).collect();
        let (mut gone, slides) = self.really_gone(&missing)?;
        if only.is_none() {
            // There is no address to ask for a slide, so two whole comparisons have to miss it.
            gone.extend(slides.intersection(&self.slides_doubt));
            self.slides_doubt = slides;
        }
        // A login that stopped working gives an empty answer to some of these questions.
        self.check_sign_in()?;
        // What moved out of a space before that went is still there.
        let more = known
            .iter()
            .filter(|(id, it)| spaces_gone.contains(&it.space) && !there.contains(*id));
        gone.extend(more.map(|(id, _)| *id));
        let gone: HashSet<u64> = gone.into_iter().collect();
        let gone: Vec<u64> = gone.into_iter().collect();
        let count = gone.len();
        let gone = match only {
            None => agreed(&mut self.doubt, gone, known.len()),
            // The comparison of everything decides about that.
            Some(_) => agreed(&mut HashSet::new(), gone, known.len()),
        };
        let is_sure = gone.len() == count;
        let trees = gone.iter().filter_map(|id| Some(known.get(id)?.space));
        let trees = trees.collect();
        self.remove(gone, trees)?;
        if is_sure && !spaces_gone.is_empty() {
            self.store.remove_spaces(&spaces_gone)?;
            self.way.tell(WikiEvent::Spaces);
        }
        if only.is_none() {
            let me = self.way.site.account_id().to_string();
            self.store.start_notices(&me, self.now())?;
            self.store.drop_old_notices(self.now())?;
            if !self.store.is_copied()? {
                self.store.set_copied()?;
                self.wake_the_rest();
            }
            if self.details_round <= Instant::now() {
                self.details_round = Instant::now() + HOUR;
                let all = self.store.spaces()?.into_iter().map(|it| it.id);
                self.details.extend(all);
                self.wake(Part::Details);
                self.no_extras.clear();
                if !self.no_text.is_empty() {
                    self.no_text.clear();
                    self.texts_changed = true;
                    self.wake(Part::Texts);
                }
            }
        }
        Ok(())
    }

    /// Gives the spaces that are gone. `None` when this person has no Confluence.
    fn compare_spaces(&mut self) -> Result<Option<Vec<u64>>, Halt> {
        let me = self.way.site.account_id().to_string();
        let all = match self.ask(|client| spaces::all(client, &me)) {
            Err(Halt::Asked(Asked::Gone | Asked::NotAllowed)) => return Ok(None),
            all => all?,
        };
        self.no_access = false;
        let there: HashSet<u64> = all.iter().map(|it| it.id).collect();
        let missing = self.store.spaces()?.into_iter().map(|it| it.id);
        let mut gone: Vec<u64> = missing.filter(|it| !there.contains(it)).collect();
        if !self.store.put_spaces(&all)?.is_empty() {
            self.way.tell(WikiEvent::Spaces);
            // A star on a space brings the texts in it.
            self.texts_changed = true;
        }
        if !gone.is_empty() {
            let there = self.ask(|client| spaces::by_id(client, &gone))?;
            self.check_sign_in()?;
            gone.retain(|it| !there.contains(it));
        }
        Ok(Some(gone))
    }

    /// When it's the second time, everything goes that Confluence would not show any more.
    fn lose_access(&mut self, known: HashMap<u64, Known>) -> Result<(), Halt> {
        if std::mem::replace(&mut self.no_access, true) && !known.is_empty() {
            self.store.copy_again()?;
            self.start_over();
            self.plans[Part::Compare as usize].due = None;
            self.way.tell(WikiEvent::Spaces);
            self.way.tell(WikiEvent::Gone(known.into_keys().collect()));
        }
        Ok(())
    }

    /// Search still has the old place of what just moved. So something in the copy that differs is
    /// asked for itself.
    fn look_closer(
        &mut self,
        mut all: Vec<Content>,
        left: &mut usize,
    ) -> Result<Vec<Content>, Halt> {
        for it in &mut all {
            let Some(old) = self.store.content(it.id)? else {
                continue;
            };
            let place = |it: &Content| (it.space, it.parent, it.position, it.status);
            if (place(&old), &old.title) == (place(it), &it.title) || *left == 0 {
                continue;
            }
            *left -= 1;
            let (id, kind) = (it.id, it.kind);
            match self.ask_one(Some(kind), id) {
                Ok(Some((now, _))) => *it = now,
                Ok(None) => {}
                // One that Confluence can't give must not keep the others away.
                Err(Halt::Asked(why)) if why != Asked::SignIn => self.check_sign_in()?,
                Err(halt) => return Err(halt),
            }
        }
        Ok(all)
    }

    /// Asks once more for what isn't in the lists, and gives what isn't there then either. What is
    /// in the trash stays, with that status. The slides that are missing come apart.
    pub(super) fn really_gone(
        &mut self,
        missing: &[(u64, Known)],
    ) -> Result<(Vec<u64>, HashSet<u64>), Halt> {
        let mut gone = Vec::new();
        for kind in [Kind::Page, Kind::Blog] {
            let asked: Vec<u64> = missing
                .iter()
                .filter(|(_, it)| it.kind == kind)
                .map(|(id, _)| *id)
                .collect();
            for some in asked.chunks(200) {
                self.breathe()?;
                let Some(plural) = plural(kind) else {
                    continue;
                };
                let mut there = HashSet::new();
                let mut next = Some(by_id(plural, some, false));
                while let Some(at) = next {
                    let answer = self.part(&at)?;
                    there.extend(ids(&answer.items)?);
                    let all = answer.items.iter().filter_map(|it| read(kind, it));
                    self.put(&all.collect::<Vec<_>>())?;
                    next = answer.next;
                }
                gone.extend(some.iter().filter(|it| !there.contains(it)));
            }
        }
        let spaces = self.store.spaces()?.into_iter().filter(|it| it.archived);
        let archived: HashSet<u64> = spaces.map(|it| it.id).collect();
        let mut slides = HashSet::new();
        for (id, it) in missing {
            match it.kind {
                Kind::Page | Kind::Blog => {}
                // Search never finds anything in an archived space.
                Kind::Slides if archived.contains(&it.space) => {}
                Kind::Slides => drop(slides.insert(*id)),
                kind => {
                    self.breathe()?;
                    match self.ask_one(Some(kind), *id) {
                        Ok(Some((content, _))) => drop(self.put(&[content])?),
                        Ok(None) => gone.push(*id),
                        // It may be there. When nothing can be reached at all, this says so.
                        Err(Halt::Asked(why)) if why != Asked::SignIn => self.check_sign_in()?,
                        Err(halt) => return Err(halt),
                    }
                }
            }
        }
        Ok((gone, slides))
    }

    pub(super) fn has_all_files(&self) -> Result<bool, Halt> {
        Ok(self.store.files_complete()?)
    }

    /// The names of all files. A list only shows a file that is new, not one that is gone.
    pub(super) fn compare_files(&mut self) -> Result<(), Halt> {
        let known = self.store.known_files()?;
        let mut there = HashSet::new();
        let mut pages = HashSet::new();
        let mut next = Some(files::all());
        while let Some(at) = next {
            self.breathe()?;
            let answer = self.part(&at)?;
            there.extend(answer.items.iter().filter_map(|it| text_in(&it["id"])));
            let mut new: Vec<_> = answer.items.iter().filter_map(files::read).collect();
            new.retain(|it| known.get(&it.id) != Some(&(it.page, it.name.clone(), it.version)));
            // One of an archived page isn't in `known`.
            let mut other = Vec::new();
            for it in new {
                let is_same = !known.contains_key(&it.id)
                    && self.store.version_of_file(&it.id)? == Some(it.version);
                if !is_same {
                    other.push(it);
                }
            }
            let new = other;
            self.store.put_files(&new)?;
            pages.extend(new.iter().map(|it| it.page));
            next = answer.next;
        }
        self.check_sign_in()?;
        let gone = known.keys().filter(|it| !there.contains(*it)).cloned();
        let gone = agreed(&mut self.files_doubt, gone.collect(), known.len());
        self.store.remove_files(&gone)?;
        pages.extend(gone.iter().filter_map(|it| Some(known.get(it)?.0)));
        self.store.set_files_complete()?;
        self.tell_changed(pages);
        Ok(())
    }
}

/// Also of what Jirst can't read, because that isn't gone.
fn ids(items: &[serde_json::Value]) -> Result<Vec<u64>, Halt> {
    let ids: Option<Vec<u64>> = items.iter().map(|it| id_in(&it["id"])).collect();
    Ok(ids.ok_or_else(|| Asked::Unexpected("something without an id".into()))?)
}
