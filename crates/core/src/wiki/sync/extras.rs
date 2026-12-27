//! Labels, emoji, likes, stars, statuses and restrictions. None of them gives a new version, so one
//! request per minute goes round over everything.

use std::time::Instant;

use super::{Halt, MINUTE, Part, WikiEvent, WikiSyncer, on_site};
use crate::wiki::{
    Asked,
    calls::content::{around, read_around},
};

/// The last content that the round had.
const LAST: &str = "sync.extras_last";
/// How many times search can say that it doesn't know something new.
const TRIES: u8 = 3;
/// The most that search gives at once.
pub(super) const MOST: usize = 200;

impl WikiSyncer {
    pub(super) fn fetch_extras(&mut self) -> Result<(), Halt> {
        self.fetch_first_extras()?;
        if !self.store.is_copied()? || self.extras_round > Instant::now() {
            return Ok(());
        }
        let last: Option<u64> = self.store.setting(LAST)?.and_then(|it| it.parse().ok());
        let ids = self.store.ids_after(last.unwrap_or(0), self.round_batch)?;
        self.extras_round = Instant::now() + MINUTE;
        if !ids.is_empty() {
            match self.ask_around(&ids)? {
                Some(found) => {
                    self.round_worked = true;
                    if found.is_empty() {
                        self.check_sign_in()?;
                    }
                    let is_last = ids.len() < self.round_batch;
                    self.round_batch = (self.round_batch * 2).min(MOST);
                    if !is_last {
                        return self.end_batch(&ids);
                    }
                }
                None if ids.len() > 1 => {
                    self.round_batch = (ids.len() / 4).max(1);
                    return Ok(());
                }
                // The next round tries this one again.
                None => return self.end_batch(&ids),
            }
        }
        self.check_sign_in()?;
        self.store.drop_setting(LAST)?;
        // When search didn't work all the time, nothing is known yet.
        let has_read = std::mem::take(&mut self.round_worked) || (last.is_none() && ids.is_empty());
        if has_read && !self.store.extras_complete()? {
            self.store.set_extras_complete()?;
            self.way.tell(WikiEvent::ExtrasComplete);
        }
        Ok(())
    }

    fn end_batch(&mut self, ids: &[u64]) -> Result<(), Halt> {
        let last = ids.last().map(u64::to_string).unwrap_or_default();
        Ok(self.store.set_setting(LAST, &last)?)
    }

    /// Those of the open page and of what just changed.
    fn fetch_first_extras(&mut self) -> Result<(), Halt> {
        let open = on_site(self.open).filter(|it| !self.no_extras.contains(it));
        let is_waiting = |id| self.extras_first.iter().any(|it| it.0 == id);
        if let Some(open) = open.filter(|it| !is_waiting(*it)) {
            // Asked every minute, so it doesn't have to be tried again.
            self.extras_first.push_front((open, TRIES));
        }
        let count = self.extras_batch.min(self.extras_first.len());
        let some: Vec<(u64, u8)> = self.extras_first.iter().take(count).copied().collect();
        if some.is_empty() {
            return Ok(());
        }
        let ids: Vec<u64> = some.iter().map(|it| it.0).collect();
        let Some(found) = self.ask_around(&ids)? else {
            match ids[..] {
                [one] => {
                    self.no_extras.insert(one);
                    self.extras_first.pop_front();
                }
                _ => self.extras_batch = count / 4,
            }
            self.extras_batch = self.extras_batch.max(1);
            return Ok(());
        };
        self.extras_batch = (self.extras_batch * 2).min(MOST);
        self.extras_first.drain(..count);
        let left = some.into_iter().filter(|it| !found.contains(&it.0));
        let left = left.map(|(id, tries)| (id, tries + 1));
        self.extras_first
            .extend(left.filter(|(_, tries)| *tries < TRIES));
        Ok(())
    }

    /// Stores what is around these, and gives those that search knew. `None` when it can't give
    /// one of them, although Confluence can be reached.
    fn ask_around(&mut self, ids: &[u64]) -> Result<Option<Vec<u64>>, Halt> {
        let mut found = Vec::new();
        let mut next = Some(around(ids));
        while let Some(at) = next {
            let answer = match self.part(&at) {
                Err(Halt::Asked(why)) if why != Asked::SignIn => {
                    self.check_sign_in()?;
                    return Ok(None);
                }
                answer => answer?,
            };
            found.extend(self.store_extras(&answer.items)?);
            next = answer.next;
        }
        Ok(Some(found))
    }

    /// Gives the ids that Confluence knew.
    fn store_extras(&mut self, items: &[serde_json::Value]) -> Result<Vec<u64>, Halt> {
        for direct in [&mut self.direct, &mut self.direct_limits] {
            direct.retain(|_, at| at.elapsed() < MINUTE);
        }
        let mut all: Vec<_> = items.iter().filter_map(read_around).collect();
        for it in &mut all {
            // Search is behind what Confluence said about the page itself.
            if self.direct.contains_key(&it.id) {
                it.extras = None;
            }
            if self.direct_limits.contains_key(&it.id) {
                it.limits = None;
            }
        }
        let changed = self.store.put_around(&all)?;
        if !changed.is_empty() {
            for space in self.store.spaces_of(&changed)? {
                self.way.tell(WikiEvent::Tree(space));
            }
            self.way.tell(WikiEvent::Changed(changed));
            // A star brings the text.
            self.texts_changed = true;
            self.wake(Part::Texts);
        }
        Ok(all.into_iter().map(|it| it.id).collect())
    }
}
