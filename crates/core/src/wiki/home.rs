//! What the start screens of Confluence show: where this person was and what they did, what has a
//! star, and what others did.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, hash_map::Entry};

use chrono::{DateTime, TimeDelta, Utc};

use super::{Content, Kind, Life, Space, Store, edits::MakeAs, reading_time::words};
use crate::store::StoreError;

/// How many are in [`Home::last`].
const LAST: usize = 5;
/// How long ago something can be to be news.
const NEWS: TimeDelta = TimeDelta::days(30);
const MOST_NEWS: usize = 100;
/// For [`Home::popular`].
const WEEK: TimeDelta = TimeDelta::days(7);
const MOST_POPULAR: usize = 20;
/// Whoever makes a page saves it a few times at once.
const MAKING: TimeDelta = TimeDelta::minutes(1);
/// Someone who changed a page also looks at it. For so long what they did says more.
const LOOKING: TimeDelta = TimeDelta::days(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Did {
    Opened,
    Made,
    Changed,
    Commented,
    /// On changes that aren't published.
    Wrote,
}

/// Content in a list. Its title is the one that this person sees on the page.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Item {
    pub id: u64,
    pub kind: Kind,
    pub live: bool,
    pub status: Life,
    /// Can be empty.
    pub title: String,
    pub emoji: Option<String>,
    /// The name of its space.
    pub space: Option<String>,
    pub starred: bool,
    /// The copy doesn't have it any more, and it is only here because this person wrote on it.
    pub is_gone: bool,
}

/// What a list of drafts says about one, next to its title.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Drafted {
    /// `None` when the copy can't read the text.
    pub words: Option<usize>,
    /// The title of what it goes below, when that isn't the overview. Only of one that is only here.
    pub above: Option<String>,
    /// What it was below is gone, see [`Store::draft_place`].
    pub is_lost: bool,
}

/// Something that this person did.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Mine {
    pub item: Item,
    pub did: Did,
    pub at: DateTime<Utc>,
}

/// The last thing that someone else did with it.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct News {
    pub item: Item,
    pub did: Did,
    pub at: DateTime<Utc>,
    /// An account id. `None` when Confluence doesn't say who.
    pub by: Option<String>,
    pub name: Option<String>,
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Popular {
    pub item: Item,
    pub likes: u64,
    pub comments: u64,
}

/// Everything has the last one first, unless it says otherwise.
#[derive(Clone, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Home {
    /// Where this person was last, with the most telling thing that they did.
    pub last: Vec<Mine>,
    /// What they opened in Jirst. Confluence has no request for the rest.
    pub opened: Vec<Mine>,
    pub worked: Vec<Mine>,
    /// With when anyone changed it.
    pub owned: Vec<(Item, Option<DateTime<Utc>>)>,
    pub drafts: Vec<Mine>,
    /// About each of those.
    pub drafted: HashMap<u64, Drafted>,
    /// The ones with a star and the ones that were asked for, by name.
    pub spaces: Vec<Space>,
    /// The ids of all spaces that are in the copy.
    pub known: HashSet<u64>,
    /// The same for content, by title.
    pub starred: Vec<Item>,
    /// In what has a star, or what this person watches.
    pub news: Vec<News>,
    /// By the comments of the last week, and the likes of what was made in it. Confluence doesn't
    /// say when someone liked something, so older likes don't count.
    pub popular: Vec<Popular>,
    /// Until these are true, something can be missing: at all, of stars, likes and what this person
    /// did, and of comments.
    pub is_copied: bool,
    pub knows_extras: bool,
    pub knows_comments: bool,
}

impl Home {
    /// Of a space or content in the lists with stars.
    pub fn set_star(&mut self, id: u64, on: bool) {
        for item in self.starred.iter_mut().filter(|it| it.id == id) {
            item.starred = on;
        }
        for space in self.spaces.iter_mut().filter(|it| it.id == id) {
            space.starred = Some(on);
        }
    }

    /// These left the copy. What this person wrote on them stays.
    pub fn forget(&mut self, ids: &[u64]) {
        let stays = |it: &Item| !ids.contains(&it.id);
        for list in [&mut self.last, &mut self.opened, &mut self.worked] {
            list.retain(|it| stays(&it.item));
        }
        self.owned.retain(|it| stays(&it.0));
        self.starred.retain(stays);
        self.news.retain(|it| stays(&it.item));
        self.popular.retain(|it| stays(&it.item));
    }
}

/// Makes the items of the lists.
struct Items<'a> {
    store: &'a Store,
    spaces: HashMap<u64, String>,
    /// Something of these waits, which can be another title.
    waiting: HashSet<u64>,
}

impl Items<'_> {
    fn make(&self, content: &Content) -> Result<Item, StoreError> {
        let shown = match self.waiting.contains(&content.id) {
            true => self.store.shown(content.id)?.map(|it| it.title),
            false => None,
        };
        let extras = content.extras.as_ref();
        Ok(Item {
            id: content.id,
            kind: content.kind,
            live: content.live,
            status: content.status,
            title: shown.unwrap_or_else(|| content.title.clone()),
            emoji: extras.and_then(|it| it.emoji.clone()),
            space: self.spaces.get(&content.space).cloned(),
            starred: extras.is_some_and(|it| it.starred),
            is_gone: false,
        })
    }
}

/// What this person did last with it, apart from comments.
fn work_of(content: &Content, me: &str) -> Option<(Did, DateTime<Utc>)> {
    let is_me = |who: &Option<String>| who.as_deref() == Some(me);
    let made = content.made.filter(|_| is_me(&content.made_by));
    let version = content.version.filter(|_| is_me(&content.changed_by));
    let changed = version.map(|it| it.at).max(content.contributed);
    let changed = changed.filter(|at| made.is_none_or(|made| *at > made + MAKING));
    let changed = changed.map(|at| (Did::Changed, at));
    changed.or(made.map(|at| (Did::Made, at)))
}

/// The latest per content.
fn put(all: &mut HashMap<u64, (Did, DateTime<Utc>)>, id: u64, did: Did, at: DateTime<Utc>) {
    match all.entry(id) {
        Entry::Vacant(it) => drop(it.insert((did, at))),
        Entry::Occupied(mut it) if it.get().1 < at => drop(it.insert((did, at))),
        Entry::Occupied(_) => {}
    }
}

impl Store {
    /// `me` is the account id of this person. It reads all content, so not on the thread of a screen.
    /// Spaces and content in `kept` are among the starred ones, also without a star.
    pub fn home(
        &self,
        me: &str,
        kept: &HashSet<u64>,
        now: DateTime<Utc>,
    ) -> Result<Home, StoreError> {
        let mut spaces = self.spaces()?;
        let items = Items {
            store: self,
            spaces: spaces.iter().map(|it| (it.id, it.name.clone())).collect(),
            waiting: self.edits()?.iter().map(|it| it.content).collect(),
        };
        let starred_spaces: HashSet<u64> = spaces
            .iter()
            .filter(|it| it.starred == Some(true))
            .map(|it| it.id)
            .collect();
        let leaving = self.leaving()?;
        let mut current = self.current()?;
        current.retain(|it| !leaving.contains_key(&it.id));
        let mut current: HashMap<u64, Content> =
            current.into_iter().map(|it| (it.id, it)).collect();

        let visits = self.visits()?;
        let commented = self.commented_by(me)?;
        let drafts = self.drafts()?;
        // Archived pages and drafts aren't in that list, and someone can have been there.
        let mut others = HashMap::new();
        let ids = visits.iter().chain(&commented).map(|it| it.0);
        for id in ids.chain(drafts.iter().map(|it| it.content)) {
            if !current.contains_key(&id)
                && !others.contains_key(&id)
                && let Some(mut content) = self.content(id)?
            {
                content.status = leaving.get(&id).copied().unwrap_or(content.status);
                others.insert(id, content);
            }
        }
        let is_there = |it: &&Content| it.status != Life::Trashed;
        let find = |id: u64| current.get(&id).or(others.get(&id)).filter(is_there);
        let mine = |id: u64, did: Did, at: DateTime<Utc>| {
            let content = find(id);
            let item = content.map(|it| items.make(it)).transpose()?;
            Ok::<_, StoreError>(item.map(|item| Mine { item, did, at }))
        };
        let list = |mut all: Vec<(u64, Did, DateTime<Utc>)>| {
            all.sort_by_key(|(id, _, at)| (std::cmp::Reverse(*at), *id));
            let all = all.into_iter().map(|(id, did, at)| mine(id, did, at));
            all.filter_map(Result::transpose)
                .collect::<Result<Vec<_>, _>>()
        };

        let mut worked = HashMap::new();
        for content in current.values().chain(others.values()) {
            if let Some((did, at)) = work_of(content, me) {
                put(&mut worked, content.id, did, at);
            }
        }
        for (id, at) in commented {
            put(&mut worked, id, Did::Commented, at);
        }

        let mut written = Vec::new();
        let mut last = worked.clone();
        let mut drafted = HashMap::new();
        for draft in drafts {
            let place = self.draft_place(draft.content)?;
            let home = |space: u64| spaces.iter().find(|it| it.id == space)?.home;
            // It can keep what it was started below, for when it is a page again.
            let in_tree = place.filter(|it| it.spot.make != MakeAs::BlogPost);
            let above = in_tree.and_then(|it| {
                let parent = it.spot.parent?;
                (home(it.spot.space) != Some(parent)).then_some(parent)
            });
            let above = above.map(|it| self.content(it)).transpose()?.flatten();
            let about = Drafted {
                words: draft.text.as_ref().map(|it| words(&it.doc)),
                above: above.map(|it| match it.title.trim() {
                    "" => "Untitled".into(),
                    _ => it.title,
                }),
                is_lost: place.is_some_and(|it| it.is_lost),
            };
            drafted.insert(draft.content, about);
            put(&mut last, draft.content, Did::Wrote, draft.changed);
            let mut item = match others.get(&draft.content).or(current.get(&draft.content)) {
                Some(content) => items.make(content)?,
                None => Item {
                    id: draft.content,
                    kind: Kind::Page,
                    live: false,
                    status: Life::Draft,
                    title: String::new(),
                    emoji: None,
                    space: None,
                    starred: false,
                    is_gone: true,
                },
            };
            item.title = draft.title;
            written.push(Mine {
                item,
                did: Did::Wrote,
                at: draft.changed,
            });
        }
        // Sorted by when they were there, and it says what they did if that was around then.
        let mut order = last.clone();
        for (id, at) in &visits {
            put(&mut order, *id, Did::Opened, *at);
        }
        let mut order: Vec<_> = order.into_iter().map(|(id, it)| (id, it.0, it.1)).collect();
        order.retain(|it| find(it.0).is_some());
        order.sort_by_key(|(id, _, at)| (std::cmp::Reverse(*at), *id));
        order.truncate(LAST);
        let last = order.into_iter().map(|(id, did, at)| match last.get(&id) {
            Some((did, then)) if at - *then < LOOKING => mine(id, *did, *then),
            _ => mine(id, did, at),
        });
        let mut last: Vec<Mine> = last
            .filter_map(Result::transpose)
            .collect::<Result<_, _>>()?;
        // In the order of the times that it shows.
        last.sort_by_key(|it| std::cmp::Reverse(it.at));

        let opened = visits.into_iter().map(|(id, at)| (id, Did::Opened, at));
        let opened = list(opened.collect())?;
        let worked = list(
            worked
                .into_iter()
                .map(|(id, it)| (id, it.0, it.1))
                .collect(),
        )?;

        let watched: HashSet<u64> = self.watched(false)?.into_iter().collect();
        let watched_spaces: HashSet<u64> = self.watched(true)?.into_iter().collect();
        let is_followed = |it: &Content| {
            it.extras.as_ref().is_some_and(|it| it.starred)
                || starred_spaces.contains(&it.space)
                || watched.contains(&it.id)
                || watched_spaces.contains(&it.space)
        };
        let comments = self.comments_since(now - NEWS)?;
        let mut news: HashMap<u64, (Did, DateTime<Utc>, Option<String>)> = HashMap::new();
        for content in current.values() {
            let is_mine = content.changed_by.as_deref() == Some(me);
            let Some(at) = content.changed().filter(|at| *at >= now - NEWS) else {
                continue;
            };
            if is_mine || !is_followed(content) {
                continue;
            }
            let did = match content.version.is_none_or(|it| it.number == 1) {
                true => Did::Made,
                false => Did::Changed,
            };
            news.insert(content.id, (did, at, content.changed_by.clone()));
        }
        let mut talked: HashMap<u64, u64> = HashMap::new();
        for comment in comments {
            let Some(content) = current.get(&comment.page) else {
                continue;
            };
            if comment.at >= now - WEEK {
                *talked.entry(comment.page).or_default() += 1;
            }
            let is_last = news.get(&comment.page).is_none_or(|it| it.1 < comment.at);
            if is_followed(content) && is_last && comment.by.as_deref() != Some(me) {
                news.insert(comment.page, (Did::Commented, comment.at, comment.by));
            }
        }
        let mut news: Vec<_> = news.into_iter().collect();
        news.sort_by_key(|(id, it)| (std::cmp::Reverse(it.1), *id));
        news.truncate(MOST_NEWS);
        let mut happened = Vec::new();
        for (id, (did, at, by)) in news {
            let name = match &by {
                Some(by) => self.person(by)?,
                None => None,
            };
            happened.push(News {
                item: items.make(&current[&id])?,
                did,
                at,
                by,
                name,
            });
        }

        let mut popular: Vec<(u64, u64, u64)> = Vec::new();
        for content in current.values() {
            let is_new = content.made.is_some_and(|at| at >= now - WEEK);
            let likes = content.extras.as_ref().filter(|_| is_new);
            let likes = likes.map_or(0, |it| it.likes);
            let comments = talked.get(&content.id).copied().unwrap_or(0);
            if likes + comments > 0 {
                popular.push((content.id, likes, comments));
            }
        }
        popular.sort_by_key(|(id, likes, comments)| {
            let changed = current[id].changed();
            std::cmp::Reverse((likes + comments, changed, *id))
        });
        popular.truncate(MOST_POPULAR);
        let popular = popular.into_iter().map(|(id, likes, comments)| {
            Ok(Popular {
                item: items.make(&current[&id])?,
                likes,
                comments,
            })
        });
        let popular = popular.collect::<Result<_, StoreError>>()?;

        let mut owned = Vec::new();
        let mut starred = Vec::new();
        for content in current.drain().map(|it| it.1) {
            let is_starred = content.extras.as_ref().is_some_and(|it| it.starred);
            let is_starred = is_starred || kept.contains(&content.id);
            let is_owned = content.owner.as_deref() == Some(me);
            if !(is_starred || is_owned) {
                continue;
            }
            let item = items.make(&content)?;
            if is_starred {
                starred.push(item.clone());
            }
            if is_owned {
                owned.push((item, content.changed()));
            }
        }
        owned.sort_by_key(|(item, at)| (std::cmp::Reverse(*at), item.id));
        starred.sort_by_cached_key(|it| (crate::search::fold(&it.title), it.id));
        let known = spaces.iter().map(|it| it.id).collect();
        spaces.retain(|it| it.starred == Some(true) || kept.contains(&it.id));
        spaces.sort_by_cached_key(|it| (crate::search::fold(&it.name), it.id));
        Ok(Home {
            last,
            opened,
            worked,
            owned,
            drafts: written,
            drafted,
            spaces,
            known,
            starred,
            news: happened,
            popular,
            is_copied: self.is_copied()?,
            knows_extras: self.extras_complete()?,
            knows_comments: self.comments_complete()?,
        })
    }
}
