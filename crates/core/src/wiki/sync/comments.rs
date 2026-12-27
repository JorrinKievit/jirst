//! Compares the comments of the whole site. That someone resolved, reopened or deleted one shows
//! nowhere else.

use std::collections::HashSet;

use super::{Halt, WikiSyncer, agreed};
use crate::wiki::{
    Asked, Comment,
    calls::{comments, id_in},
};

const COMMENTS_DONE: &str = "sync.comments_done";
/// From here on it takes fewer requests to read the whole lists again, with their texts.
const MANY: usize = 20;

impl WikiSyncer {
    pub(super) fn has_all_comments(&self) -> Result<bool, Halt> {
        Ok(self.store.setting(COMMENTS_DONE)?.is_some())
    }

    pub(super) fn compare_comments(&mut self) -> Result<(), Halt> {
        let is_first = !self.has_all_comments()?;
        let known = self.store.known_comments()?;
        let mut there = HashSet::new();
        let mut pages = HashSet::new();
        for list in comments::BOTH {
            let (mut missing, mut states) = (HashSet::new(), Vec::new());
            let mut next = Some(comments::all(list, is_first));
            while let Some(at) = next {
                self.breathe()?;
                let answer = self.part(&at)?;
                there.extend(answer.items.iter().filter_map(|it| id_in(&it["id"])));
                let all: Vec<_> = answer.items.iter().filter_map(comments::read).collect();
                if is_first {
                    self.put_comments(&all)?;
                    pages.extend(all.iter().map(|it| it.page));
                }
                for it in all.into_iter().filter(|_| !is_first) {
                    let old = known.get(&it.id).filter(|old| old.version == it.version);
                    match old {
                        Some(old) if (old.parent, &old.about) == (it.parent, &it.about) => {}
                        Some(_) => {
                            pages.insert(it.page);
                            states.push((it.id, it.parent, it.about));
                        }
                        // One that came in since the start, or on a page that isn't here.
                        None if self.store.version_of_comment(it.id)? == Some(it.version) => {}
                        None if self.store.version_of(it.page)?.is_none() => {}
                        None => drop(missing.insert(it.id)),
                    }
                }
                next = answer.next;
            }
            self.store.put_comment_state(&states)?;
            self.fetch_missing(list, &missing)?;
        }
        self.check_sign_in()?;
        let gone = known.keys().filter(|it| !there.contains(*it)).copied();
        let gone = agreed(&mut self.comments_doubt, gone.collect(), known.len());
        self.store.remove_comments(&gone)?;
        pages.extend(gone.iter().filter_map(|it| Some(known.get(it)?.page)));
        self.store.set_setting(COMMENTS_DONE, "yes")?;
        self.tell_changed(pages);
        Ok(())
    }

    /// Gets those that no round saw, with their texts.
    fn fetch_missing(&mut self, list: &str, missing: &HashSet<u64>) -> Result<(), Halt> {
        let mut found = Vec::new();
        if missing.len() < MANY {
            for id in missing {
                match self.ask(|client| comments::one(client, list, *id)) {
                    // One that Confluence can't give must not keep the others away.
                    Err(Halt::Asked(why)) if why != Asked::SignIn => self.check_sign_in()?,
                    one => found.extend(one?),
                }
            }
            return self.store_new_comments(&found);
        }
        let mut next = Some(comments::all(list, true));
        while let Some(at) = next {
            self.breathe()?;
            let answer = self.part(&at)?;
            let all = answer.items.iter().filter_map(comments::read);
            let new: Vec<Comment> = all.filter(|it| missing.contains(&it.id)).collect();
            self.store_new_comments(&new)?;
            next = answer.next;
        }
        Ok(())
    }

    /// Stores comments with their texts, and says so.
    pub(super) fn store_new_comments(&mut self, new: &[Comment]) -> Result<(), Halt> {
        self.put_comments(new)?;
        self.tell_changed(new.iter().map(|it| it.page).collect());
        Ok(())
    }
}
