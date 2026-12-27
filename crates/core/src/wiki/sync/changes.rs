//! What others changed since the last time: the newest of each list, back to something that the copy
//! has. No clock is needed for that.

use std::collections::HashSet;

use super::{Halt, WikiEvent, WikiSyncer};
use crate::wiki::{
    Kind, Of, Task,
    calls::{
        comments, files,
        lists::{newest, plural, read},
        tasks::tasks,
        watch::mine,
    },
};

impl WikiSyncer {
    pub(super) fn fetch_changes(&mut self) -> Result<(), Halt> {
        for kind in [Kind::Page, Kind::Blog] {
            let mut next = plural(kind).map(|it| newest(it, false));
            while let Some(at) = next {
                let answer = self.part(&at)?;
                let all: Vec<_> = answer
                    .items
                    .iter()
                    .filter_map(|it| read(kind, it))
                    .collect();
                // The last one tells, because the first can be one that someone just opened.
                let is_known = match all.last() {
                    Some(it) => self.store.version_of(it.id)? == Some(it.version),
                    None => true,
                };
                self.put(&all)?;
                next = answer.next.filter(|_| !is_known);
                self.breathe()?;
            }
        }
        if self.has_all_comments()? {
            for list in comments::BOTH {
                self.fetch_new_comments(list)?;
            }
        }
        if self.has_all_files()? {
            self.fetch_new_files()?;
        }
        Ok(())
    }

    fn fetch_new_comments(&mut self, list: &str) -> Result<(), Halt> {
        let mut next = Some(newest(list, true));
        while let Some(at) = next {
            let answer = self.part(&at)?;
            let (mut new, mut is_known) = (Vec::new(), true);
            for it in answer.items.iter().filter_map(comments::read) {
                // One of a page that this person can't have never gets in.
                is_known = self.store.version_of_comment(it.id)? == Some(it.version)
                    || self.store.version_of(it.page)?.is_none();
                if !is_known {
                    new.push(it);
                }
            }
            self.store_new_comments(&new)?;
            next = answer.next.filter(|_| !is_known);
            self.breathe()?;
        }
        Ok(())
    }

    fn fetch_new_files(&mut self) -> Result<(), Halt> {
        let mut next = Some(newest("attachments", false));
        while let Some(at) = next {
            let answer = self.part(&at)?;
            let (mut new, mut is_known) = (Vec::new(), true);
            for it in answer.items.iter().filter_map(files::read) {
                is_known = self.store.version_of_file(&it.id)? == Some(it.version)
                    || self.store.version_of(it.page)?.is_none();
                if !is_known {
                    new.push(it);
                }
            }
            self.store.put_files(&new)?;
            let pages: HashSet<u64> = new.iter().map(|it| it.page).collect();
            self.tell_changed(pages);
            next = answer.next.filter(|_| !is_known);
            self.breathe()?;
        }
        Ok(())
    }

    /// What this person watches.
    pub(super) fn fetch_watched(&mut self) -> Result<(), Halt> {
        // ponytail: search is up to half a minute behind, so what someone changes in the browser just
        // before this comes an hour later.
        let (content, spaces) = self.ask(mine)?;
        self.check_sign_in()?;
        Ok(self.store.set_watched(&content, &spaces, self.now())?)
    }

    /// What this person has to do, and what they gave others.
    pub(super) fn fetch_tasks(&mut self) -> Result<(), Halt> {
        let me = Of::Me(self.way.site.account_id().into());
        let all = self.ask(|client| tasks(client, &me))?;
        self.check_sign_in()?;
        let people = |it: &Task| [it.assigned.clone(), it.by.clone(), it.done_by.clone()];
        let people: Vec<String> = all.iter().flat_map(people).flatten().collect();
        self.meet(people.iter());
        if self.store.replace_tasks(&all)? {
            self.way.tell(WikiEvent::Tasks);
        }
        Ok(())
    }

    pub(super) fn tell_changed(&self, pages: HashSet<u64>) {
        if !pages.is_empty() {
            self.way
                .tell(WikiEvent::Changed(pages.into_iter().collect()));
        }
    }
}
