//! Several work items at once, by id. It knows nothing about cards, because lists use it too.

use jirst_core::edits::MOST_AT_ONCE;

/// What to say when someone selects more than fits.
pub const TOO_MANY: &str = "You can change 1,000 at once";

#[derive(Clone, Default)]
pub struct Selection {
    /// The last one is where someone is, and what the panel shows.
    ids: Vec<u64>,
    /// Where Shift goes on from, and what was selected before that.
    from: Option<u64>,
    before: Vec<u64>,
}

impl Selection {
    /// In the order in which they were selected.
    pub fn ids(&self) -> &[u64] {
        &self.ids
    }

    pub fn last(&self) -> Option<u64> {
        self.ids.last().copied()
    }

    pub fn has(&self, id: u64) -> bool {
        self.ids.contains(&id)
    }

    pub fn is_several(&self) -> bool {
        self.ids.len() > 1
    }

    /// Selects this one and nothing else.
    pub fn only(&mut self, id: Option<u64>) {
        self.ids = id.into_iter().collect();
        self.from = id;
        self.before.clear();
    }

    /// Adds one, or takes it out. `false` when it doesn't fit.
    pub fn flip(&mut self, id: u64) -> bool {
        match self.ids.iter().position(|it| *it == id) {
            Some(at) => drop(self.ids.remove(at)),
            None if self.ids.len() >= MOST_AT_ONCE => return false,
            None => self.ids.push(id),
        }
        self.from = self.last();
        self.before.clone_from(&self.ids);
        true
    }

    /// Selects everything from where someone started up to this one, next to what they selected
    /// before that. `order` is how they are on the screen. `false` when not all of it fits.
    pub fn extend(&mut self, order: &[u64], to: u64) -> bool {
        let place = |id: u64| order.iter().position(|it| *it == id);
        let Some(end) = place(to) else { return true };
        // From somewhere else, such as another column, there is nothing in between.
        let Some(start) = self.from.and_then(place) else {
            return self.has(to) || self.flip(to);
        };
        let range: Vec<u64> = match start <= end {
            true => order[start..=end].to_vec(),
            false => order[end..=start].iter().rev().copied().collect(),
        };
        let mut ids = self.before.clone();
        ids.retain(|id| !range.contains(id));
        let room = MOST_AT_ONCE.saturating_sub(ids.len());
        let fits = range.len() <= room;
        ids.extend(range.into_iter().take(room.max(1)));
        self.ids = ids;
        fits
    }

    /// Jira gave a new one its real id.
    pub fn is_real(&mut self, was: u64, id: u64) {
        let all = self.ids.iter_mut().chain(&mut self.before);
        all.chain(&mut self.from)
            .filter(|it| **it == was)
            .for_each(|it| *it = id);
    }

    /// Forgets those that are gone.
    pub fn keep(&mut self, is_here: impl Fn(u64) -> bool) {
        self.ids.retain(|id| is_here(*id));
        self.before.retain(|id| is_here(*id));
        self.from = self.from.filter(|id| is_here(*id)).or(self.last());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_and_shrinks() {
        let order = [1, 2, 3, 4, 5];
        let mut all = Selection::default();
        all.only(Some(9));
        assert!(all.flip(2));
        assert!(all.extend(&order, 4));
        assert_eq!(all.ids(), [9, 2, 3, 4]);
        // Back past where it started. What was selected before stays.
        all.extend(&order, 1);
        assert_eq!(all.ids(), [9, 2, 1]);
        all.flip(2);
        assert_eq!((all.ids(), all.last()), (&[9, 1][..], Some(1)));
        // Nothing lies between a card and one of another column.
        all.only(Some(9));
        all.extend(&order, 3);
        assert_eq!(all.ids(), [9, 3]);
        all.keep(|id| id == 9);
        assert_eq!((all.last(), all.is_several()), (Some(9), false));
        all.only(None);
        all.extend(&order, 3);
        assert_eq!(all.ids(), [3]);
    }

    #[test]
    fn stops_at_the_most() {
        let order: Vec<u64> = (0..1500).collect();
        let mut all = Selection::default();
        all.only(Some(10));
        assert!(!all.extend(&order, 1400));
        assert_eq!((all.ids().len(), all.last()), (1000, Some(1009)));
        assert!(!all.flip(1400));
        assert_eq!(all.ids().len(), 1000);
        assert!(all.flip(1009));
        assert!(all.flip(1400));
    }
}
