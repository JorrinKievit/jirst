//! The content that macros list: everything of the copy that isn't archived, in the trash or a
//! draft, read once for all macros of a page.

use std::collections::{HashMap, HashSet};

use crate::{
    adf,
    store::StoreError,
    wiki::{
        Content, Kind, Space, Store,
        cql::{Area, Hit, Page, Pages, What},
    },
};

pub(super) struct Site {
    /// In the order of the content tree.
    pub all: Vec<Content>,
    /// Without archived ones.
    pub spaces: Vec<Space>,
    /// Where in `all` each one is.
    at: HashMap<u64, usize>,
    /// What is directly below each one, without blog posts.
    below: HashMap<u64, Vec<usize>>,
    /// Whether everything is in it. Until then something can be missing.
    pub is_whole: bool,
}

impl Site {
    pub fn read(store: &Store) -> Result<Site, StoreError> {
        let mut spaces = store.spaces()?;
        spaces.retain(|it| !it.archived);
        let here: HashSet<u64> = spaces.iter().map(|it| it.id).collect();
        let mut all = store.current()?;
        all.retain(|it| here.contains(&it.space));
        all.sort_by_key(|it| (it.position.is_none(), it.position, it.id));
        let mut below: HashMap<u64, Vec<usize>> = HashMap::new();
        for (at, it) in all.iter().enumerate() {
            if let Some(parent) = it.parent.filter(|_| it.kind != Kind::Blog) {
                below.entry(parent).or_default().push(at);
            }
        }
        Ok(Site {
            at: all.iter().enumerate().map(|(at, it)| (it.id, at)).collect(),
            all,
            spaces,
            below,
            is_whole: store.is_copied()?,
        })
    }

    pub fn get(&self, id: u64) -> Option<&Content> {
        self.at.get(&id).map(|at| &self.all[*at])
    }

    pub fn space(&self, id: u64) -> Option<&Space> {
        self.spaces.iter().find(|it| it.id == id)
    }

    /// In the order of the tree.
    pub fn below(&self, id: u64) -> Vec<&Content> {
        let all = self.below.get(&id).into_iter().flatten();
        all.map(|at| &self.all[*at]).collect()
    }

    /// What is at the top of the tree of a space. Also what is below something that this person
    /// can't see.
    pub fn top(&self, space: u64) -> Vec<&Content> {
        let is_top = |it: &&Content| {
            it.space == space
                && it.kind != Kind::Blog
                && it
                    .parent
                    .is_none_or(|parent| !self.at.contains_key(&parent))
        };
        self.all.iter().filter(is_top).collect()
    }
}

/// The copy, for a query of a macro.
pub(super) struct Asked<'a> {
    pub site: &'a Site,
    pub store: &'a Store,
    /// What has its text in the copy.
    pub texts: &'a HashSet<u64>,
    /// Leaves the content out, to find out whether a query could have something else than content
    /// in its answer.
    pub only_others: bool,
}

fn what(kind: Kind) -> What {
    match kind {
        Kind::Page => What::Page,
        Kind::Blog => What::Blog,
        Kind::Folder => What::Folder,
        Kind::Whiteboard => What::Whiteboard,
        Kind::Database => What::Database,
        Kind::Link => What::Link,
        Kind::Slides => What::Slides,
    }
}

impl Pages for Asked<'_> {
    fn pages(&self) -> Vec<Page<'_>> {
        if self.only_others {
            return Vec::new();
        }
        let all = self.site.all.iter().map(|it| Page {
            id: it.id,
            what: what(it.kind),
            space: it.space,
            parent: Some(it.parent),
            title: &it.title,
            live: it.live,
            made: it.made,
            made_by: it.made_by.as_deref(),
            changed: it.changed(),
            changed_by: it.changed_by.as_deref(),
            owner: it.owner.as_deref(),
            labels: it.extras.as_ref().map(|it| &*it.labels),
            starred: it.extras.as_ref().map(|it| it.starred),
            watched: None,
            mentions: None,
            // Only pages and blog posts have one.
            has_text: !matches!(it.kind, Kind::Page | Kind::Blog) || self.texts.contains(&it.id),
        });
        all.collect()
    }

    fn spaces(&self) -> Vec<Area<'_>> {
        let all = self.site.spaces.iter().map(|it| Area {
            id: it.id,
            key: &it.key,
            title: &it.name,
            // The copy doesn't have the others, and an unknown one makes the query ask Confluence.
            kind: if it.personal { "personal" } else { "" },
            categories: it.categories.as_deref(),
            starred: it.starred,
        });
        all.collect()
    }

    fn has(&self, what: What) -> bool {
        match self.only_others {
            true => !matches!(what, What::Comment | What::File | What::Space),
            // The others are for a note next to the list.
            false => self.site.is_whole || matches!(what, What::Comment | What::File | What::Space),
        }
    }

    fn text(&self, page: Hit) -> Option<String> {
        match self.store.text(page.id).ok()? {
            Some(text) => Some(adf::plain(&text.doc)),
            None => (!matches!(page.what, What::Page | What::Blog)).then(String::new),
        }
    }

    fn starting(&self, letters: &str) -> Option<HashSet<Hit>> {
        let ids = self.store.starting(letters).ok()?;
        let hit = |id: u64| {
            let it = self.site.get(id)?;
            let what = what(it.kind);
            Some(Hit { what, id })
        };
        Some(ids.into_iter().filter_map(hit).collect())
    }
}
