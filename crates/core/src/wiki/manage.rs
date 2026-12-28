//! Everything in a space, or what a search found, as a list to change several at once: what it
//! shows, what stays in it, its order, and a file of it.

#[cfg(test)]
mod tests;

use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    io::{self, Write},
};

use chrono::{DateTime, TimeDelta, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use super::{Kind, Life, PageStatus, Space, Store, find::Known, links::link_to};
use crate::{
    query::{Choice, Plain, Test, basic::CURRENT_USER, write_table},
    search::fold,
    site::SiteUrl,
    store::StoreError,
};

/// As many as can be changed at once. At two per second that is some four minutes.
pub const MOST: usize = 500;

/// What a list can show beside the title.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Column {
    Kind,
    Status,
    Owner,
    Changed,
    ChangedBy,
    Created,
    Labels,
    Place,
    Space,
    /// Only when someone asks for it, because each needs a request.
    Views,
}

impl Column {
    pub const ALL: [Column; 10] = [
        Column::Kind,
        Column::Status,
        Column::Owner,
        Column::Changed,
        Column::ChangedBy,
        Column::Created,
        Column::Labels,
        Column::Place,
        Column::Space,
        Column::Views,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Column::Kind => "Type",
            Column::Status => "Status",
            Column::Owner => "Owner",
            Column::Changed => "Last updated",
            Column::ChangedBy => "Updated by",
            Column::Created => "Created",
            Column::Labels => "Labels",
            Column::Place => "Place",
            Column::Space => "Space",
            Column::Views => "Views",
        }
    }
}

/// One content of the list, with everything that it shows.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Line {
    pub id: u64,
    pub kind: Kind,
    pub live: bool,
    pub title: String,
    pub space: u64,
    /// The name of that.
    pub in_space: String,
    /// How deep it is in the tree. 0 for a blog post and in a search.
    pub level: usize,
    /// The titles above it, the highest first.
    pub place: String,
    pub status: Option<PageStatus>,
    pub owner: Option<String>,
    pub owner_name: Option<String>,
    pub changed: Option<DateTime<Utc>>,
    pub changed_by: Option<String>,
    pub made: Option<DateTime<Utc>>,
    pub labels: Vec<String>,
    /// Whether the copy knows its labels and status.
    pub is_known: bool,
    /// In the browser.
    pub url: Option<String>,
}

pub enum Source<'a> {
    Space(u64),
    /// What a search found, in its order.
    These(&'a [u64]),
}

#[derive(Clone, Default)]
pub struct Lines {
    /// In the order of the tree, and blog posts behind that.
    pub all: Vec<Line>,
    /// What is directly below each.
    children: HashMap<u64, Vec<u64>>,
    /// What another page links to.
    linked: HashSet<u64>,
    /// Whether the copy knows every link. Until then something can seem to have none.
    pub knows_links: bool,
    /// Whether everything is in the copy.
    pub is_whole: bool,
    /// The same for labels and statuses.
    pub has_labels: bool,
}

impl Lines {
    /// Reads whole trees, so call it outside the thread of the screen.
    pub fn read(
        store: &Store,
        known: &Known,
        site: &SiteUrl,
        source: &Source,
    ) -> Result<Lines, StoreError> {
        let people: HashMap<&str, &str> = known
            .people
            .iter()
            .map(|(id, name)| (&**id, &**name))
            .collect();
        let name = |id: &Option<String>| Some((*people.get(id.as_deref()?)?).to_string());
        let spaces: HashMap<u64, &Space> = known.spaces.iter().map(|it| (it.id, it)).collect();
        // Moves and titles that wait are only in the tree.
        let nodes = match source {
            Source::Space(space) => {
                let tree = store.tree(*space)?;
                tree.rows.into_iter().chain(tree.other).collect()
            }
            Source::These(_) => Vec::new(),
        };
        let shown: HashMap<u64, (Option<u64>, &str)> = nodes
            .iter()
            .map(|it| (it.id, (it.parent, &*it.title)))
            .collect();
        let above = |id: u64| -> Option<(Option<u64>, &str)> {
            let of_known = || known.get(id).map(|it| (it.parent, &*it.title));
            shown.get(&id).copied().or_else(of_known)
        };
        let place = |id: u64, home: Option<u64>| {
            let (mut titles, mut seen) = (Vec::new(), HashSet::from([id]));
            let mut up = above(id).and_then(|it| it.0);
            // Two pages can be each other's parent while a move is halfway.
            while let Some(id) = up.filter(|it| seen.insert(*it)) {
                let Some((parent, title)) = above(id) else {
                    break;
                };
                if Some(id) != home {
                    titles.push(title);
                }
                up = parent;
            }
            titles.reverse();
            titles.join(" / ")
        };
        let line = |id: u64, level: usize, space: Option<u64>| {
            let it = known.get(id)?;
            let of = spaces.get(&space.unwrap_or(it.space)).copied();
            let extras = it.extras.as_ref();
            Some(Line {
                id,
                kind: it.kind,
                live: it.live,
                title: above(id).map_or(String::new(), |it| it.1.to_string()),
                space: space.unwrap_or(it.space),
                in_space: of.map_or(String::new(), |it| it.name.clone()),
                level,
                place: place(id, of.and_then(|it| it.home)),
                status: extras.and_then(|it| it.status.clone()),
                owner: it.owner.clone(),
                owner_name: name(&it.owner),
                changed: it.changed(),
                changed_by: name(&it.changed_by),
                made: it.made,
                labels: extras.map_or(Vec::new(), |it| it.labels.clone()),
                is_known: extras.is_some(),
                url: of
                    .and_then(|of| link_to(site, &of.key, it, None, None))
                    .map(String::from),
            })
        };
        let all: Vec<Line> = match source {
            Source::Space(space) => {
                let current = nodes.iter().filter(|it| it.status == Life::Current);
                let current = current.filter_map(|it| line(it.id, it.level, Some(*space)));
                let posts = known.content.iter();
                let posts = posts.filter(|it| it.kind == Kind::Blog && it.space == *space);
                let mut posts: Vec<Line> = posts.filter_map(|it| line(it.id, 0, None)).collect();
                posts.sort_by_key(|it| (std::cmp::Reverse(it.made), it.id));
                current.chain(posts).collect()
            }
            Source::These(ids) => ids.iter().filter_map(|id| line(*id, 0, None)).collect(),
        };
        let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
        for it in &known.content {
            if let Some(parent) = above(it.id).and_then(|it| it.0) {
                children.entry(parent).or_default().push(it.id);
            }
        }
        Ok(Lines {
            all,
            children,
            linked: store.linked(site, &known.content)?,
            knows_links: store.knows_all_links()?,
            is_whole: known.is_whole,
            has_labels: known.has_labels,
        })
    }

    /// Itself and everything below it, at any depth, also what the list doesn't show.
    pub fn with_below(&self, id: u64) -> HashSet<u64> {
        let (mut all, mut next) = (HashSet::from([id]), vec![id]);
        while let Some(id) = next.pop() {
            for child in self.children.get(&id).into_iter().flatten() {
                if all.insert(*child) {
                    next.push(*child);
                }
            }
        }
        all
    }

    /// These without those that have another one of them above them.
    pub fn tops(&self, ids: &[u64]) -> Vec<u64> {
        let below = |id: &u64| {
            let mut all = self.with_below(*id);
            all.remove(id);
            all
        };
        let below: HashSet<u64> = ids.iter().flat_map(below).collect();
        ids.iter()
            .filter(|it| !below.contains(it))
            .copied()
            .collect()
    }

    /// Nobody may see these here any more.
    pub fn forget(&mut self, ids: &[u64]) {
        self.all.retain(|it| !ids.contains(&it.id));
    }

    /// The names of the statuses in the list, with how often each is used. `None` is without one.
    pub fn statuses(&self) -> Vec<(Option<String>, usize)> {
        count(self.all.iter().filter(|it| it.is_known).map(|it| {
            let name = it.status.as_ref().map(|it| it.name.clone());
            (name.clone(), name)
        }))
        .into_iter()
        .map(|(_, name, count)| (name, count))
        .collect()
    }

    /// The owners by account id, with their names and how much each has.
    pub fn owners(&self) -> Vec<(Option<String>, Option<String>, usize)> {
        count(
            self.all
                .iter()
                .map(|it| (it.owner.clone(), it.owner_name.clone())),
        )
    }
}

type Counted = (Option<String>, Option<String>, usize);

fn count(all: impl Iterator<Item = (Option<String>, Option<String>)>) -> Vec<Counted> {
    let mut counts: BTreeMap<_, usize> = BTreeMap::new();
    for it in all {
        *counts.entry(it).or_default() += 1;
    }
    let counts = counts.into_iter();
    counts.map(|((id, name), it)| (id, name, it)).collect()
}

/// The filters that a search in Confluence doesn't have.
#[derive(Clone, Default, PartialEq)]
pub struct Wanted {
    /// By name.
    pub status: Option<Test>,
    /// By account id.
    pub owner: Option<Test>,
    /// Not changed for this many days.
    pub quiet: Option<i64>,
    /// Nothing links to it.
    pub unlinked: bool,
    /// Its owner doesn't work here any more.
    pub without_owner: bool,
}

impl Wanted {
    pub fn is_empty(&self) -> bool {
        *self == Wanted::default()
    }

    /// `left` are the people that don't work here any more.
    pub fn fits(
        &self,
        it: &Line,
        lines: &Lines,
        left: &HashSet<String>,
        me: &str,
        now: DateTime<Utc>,
    ) -> bool {
        let status = it.status.as_ref().map(|it| &*it.name);
        let is_quiet = |days| {
            it.changed
                .is_some_and(|at| at < now - TimeDelta::days(days))
        };
        let has_left = || it.owner.as_ref().is_some_and(|it| left.contains(it));
        // What isn't known fits no filter on it, also not "without a status".
        self.status
            .as_ref()
            .is_none_or(|test| test.is_empty() || it.is_known && passes(test, status, me))
            && self
                .owner
                .as_ref()
                .is_none_or(|test| passes(test, it.owner.as_deref(), me))
            && self.quiet.is_none_or(is_quiet)
            && (!self.unlinked || !lines.linked.contains(&it.id))
            && (!self.without_owner || has_left())
    }
}

/// Unlike in JQL, something without a value passes a filter on what it may not be.
fn passes(test: &Test, value: Option<&str>, me: &str) -> bool {
    let has = |all: &[Option<Choice>]| {
        all.iter().any(|choice| match (choice, value) {
            (None, None) => true,
            (Some(choice), Some(value)) => choice
                .ids
                .iter()
                .any(|id| id == value || id == CURRENT_USER && value == me),
            _ => false,
        })
    };
    match test {
        Test::Any(all) => all.is_empty() || has(all),
        Test::NoneOf(all) => !has(all),
        _ => true,
    }
}

/// Puts these in the order of a column, up or down. `None` is the title. What has nothing there
/// comes last, whichever way it goes, and equal ones keep their order. Views are only known of some,
/// so there is no order by them.
pub fn sort(all: &mut [&Line], by: Option<Column>, down: bool) {
    let key = |it: &Line| -> Option<(i64, String)> {
        let words = |text: &str| Some((0, fold(text))).filter(|it| !it.1.is_empty());
        let time = |at: Option<DateTime<Utc>>| Some((at?.timestamp_millis(), String::new()));
        match by {
            None => words(&it.title),
            Some(Column::Kind) => Some((kind_place(it), String::new())),
            Some(Column::Status) => words(&it.status.as_ref()?.name),
            Some(Column::Owner) => words(it.owner_name.as_ref()?),
            Some(Column::Changed) => time(it.changed),
            Some(Column::ChangedBy) => words(it.changed_by.as_ref()?),
            Some(Column::Created) => time(it.made),
            Some(Column::Labels) => words(&it.labels.join(" ")),
            Some(Column::Place) => words(&it.place),
            Some(Column::Space) => words(&it.in_space),
            Some(Column::Views) => None,
        }
    };
    let mut keyed: Vec<_> = all.iter().map(|it| (key(it), *it)).collect();
    keyed.sort_by(|(a, _), (b, _)| match (a, b) {
        (Some(a), Some(b)) if down => b.cmp(a),
        (Some(a), Some(b)) => a.cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });
    for (place, (_, it)) in all.iter_mut().zip(keyed) {
        *place = it;
    }
}

fn kind_place(it: &Line) -> i64 {
    let place = Kind::ALL.iter().position(|kind| *kind == it.kind);
    place.unwrap_or_default() as i64 * 2 + i64::from(it.live)
}

/// These as a table, with their addresses. `kind` is what the screen calls a kind.
pub fn csv(
    out: &mut impl Write,
    all: &[&Line],
    columns: &[Column],
    views: &HashMap<u64, u64>,
    zone: Tz,
    kind: impl Fn(&Line) -> &'static str,
) -> io::Result<()> {
    let head = ["Title"].into_iter();
    let head = head
        .chain(columns.iter().map(|it| it.name()))
        .chain(["Link"]);
    let mut rows = vec![head.map(|it| Plain::Text(it.into())).collect::<Vec<_>>()];
    let text = |it: &str| Plain::Text(it.into());
    let time = |at: Option<DateTime<Utc>>| {
        let at = at.map(|it| it.with_timezone(&zone).format("%Y-%m-%d %H:%M").to_string());
        Plain::Value(at.unwrap_or_default())
    };
    for it in all {
        let mut row = vec![text(&it.title)];
        row.extend(columns.iter().map(|column| match column {
            Column::Kind => text(kind(it)),
            Column::Status => text(it.status.as_ref().map_or("", |it| &it.name)),
            Column::Owner => text(it.owner_name.as_deref().unwrap_or_default()),
            Column::Changed => time(it.changed),
            Column::ChangedBy => text(it.changed_by.as_deref().unwrap_or_default()),
            Column::Created => time(it.made),
            Column::Labels => text(&it.labels.join(", ")),
            Column::Place => text(&it.place),
            Column::Space => text(&it.in_space),
            Column::Views => {
                let views = views.get(&it.id).map(u64::to_string);
                Plain::Value(views.unwrap_or_default())
            }
        }));
        row.push(text(it.url.as_deref().unwrap_or_default()));
        rows.push(row);
    }
    write_table(out, &rows)
}
