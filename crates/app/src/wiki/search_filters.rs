//! What there is to choose in the filters of a search in Confluence.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use chrono::Weekday;
use gpui_kit::{App, Entity};
use jirst_core::{
    query::{Choice, Control, FilterOn, Found, Test, basic::CURRENT_USER},
    wiki::{
        Content, Kind,
        calls::people::FORMER,
        find::{self, CHANGED, KIND, KINDS, Known, LABEL, PERSON, SPACE, UNDER},
    },
};

use super::finder::Finder;
use crate::{fields::choice::Look, filter_bar::Offers, shell::LocalCopy};

/// In the order of Confluence. They always have a button.
pub const FIELDS: [(&str, &str, Control); 6] = [
    (SPACE, "Space", Control::Choices),
    (PERSON, "Contributor", Control::People),
    (KIND, "Type", Control::Choices),
    (CHANGED, "Last modified", Control::Period),
    (LABEL, "Label", Control::Choices),
    (UNDER, "Pages under", Control::Choices),
];

pub struct FromCopy {
    pub finder: Entity<Finder>,
    pub jira: LocalCopy,
    /// Whether archived spaces are there to choose.
    pub archived: Rc<Cell<bool>>,
    /// Only these count, such as those of one space. `None` is everything.
    pub among: Option<Rc<RefCell<HashSet<u64>>>>,
}

/// CQL has another word for them.
const LINKS: (&str, &str) = ("embed", "Smart links");

/// What [`KINDS`] calls it.
fn kind_of(it: &Content) -> Option<&'static str> {
    Some(match it.kind {
        Kind::Page if it.live => "live",
        Kind::Page => "page",
        Kind::Blog => "blogpost",
        Kind::Folder => "folder",
        Kind::Whiteboard => "whiteboard",
        Kind::Database => "database",
        Kind::Slides => "slide",
        Kind::Link => return None,
    })
}

fn found(name: impl Into<String>, id: impl Into<String>, count: usize) -> Found {
    Found {
        choice: Some(Choice {
            name: name.into(),
            ids: vec![id.into()],
        }),
        count,
    }
}

impl FromCopy {
    fn choices(&self, field: &str, known: &Known, me: &str) -> Vec<Found> {
        let archived: HashSet<u64> = match self.archived.get() {
            true => HashSet::new(),
            false => {
                let archived = known.spaces.iter().filter(|it| it.archived);
                archived.map(|it| it.id).collect()
            }
        };
        let among = self.among.as_ref().map(|it| it.borrow());
        let content = || {
            let all = known.content.iter();
            let all = all.filter(|it| !archived.contains(&it.space));
            all.filter(|it| among.as_ref().is_none_or(|among| among.contains(&it.id)))
        };
        let mut all: Vec<Found> = match field {
            SPACE => {
                let mut counts: HashMap<u64, usize> = HashMap::new();
                content().for_each(|it| *counts.entry(it.space).or_default() += 1);
                let spaces = known.spaces.iter().filter(|it| !archived.contains(&it.id));
                let spaces = spaces.map(|it| {
                    found(
                        &*it.name,
                        &*it.key,
                        counts.get(&it.id).copied().unwrap_or(0),
                    )
                });
                spaces.collect()
            }
            KIND => {
                let mut counts: HashMap<&str, usize> = HashMap::new();
                for kind in content().filter_map(kind_of) {
                    *counts.entry(kind).or_default() += 1;
                }
                let files = known.files.iter().filter_map(|it| known.get(it.page));
                let files = files.filter(|it| !archived.contains(&it.space)).count();
                counts.insert("attachment", files);
                // In their own order. A list of content has no files and comments, but smart links.
                let is_list = among.is_some();
                let links = content().filter(|it| it.kind == Kind::Link).count();
                counts.insert(LINKS.0, links);
                let count = |id: &str| counts.get(id).copied().unwrap_or(0);
                let kinds = KINDS
                    .iter()
                    .filter(|it| !is_list || !["attachment", "comment"].contains(&it.0));
                let kinds = kinds.chain(is_list.then_some(&LINKS));
                return kinds
                    .map(|(id, name)| found(*name, *id, count(id)))
                    .collect();
            }
            PERSON => {
                let mut counts: HashMap<&str, usize> = HashMap::new();
                for it in content() {
                    let both: HashSet<&str> = [&it.made_by, &it.changed_by]
                        .into_iter()
                        .filter_map(|it| it.as_deref())
                        .collect();
                    both.into_iter()
                        .for_each(|it| *counts.entry(it).or_default() += 1);
                }
                let count = |id: &str| counts.get(id).copied().unwrap_or(0);
                let people = known.people.iter();
                // Many can have that name, so nobody could choose.
                let people = people.filter(|it| it.0 != me && it.1 != FORMER);
                let people = people.map(|(id, name)| found(&**name, &**id, count(id)));
                let mut people: Vec<Found> = people.collect();
                people.push(found("Current user", CURRENT_USER, count(me)));
                people
            }
            LABEL => {
                let mut counts: HashMap<&str, usize> = HashMap::new();
                let labels = content().filter_map(|it| it.extras.as_ref());
                for label in labels.flat_map(|it| &it.labels) {
                    *counts.entry(label).or_default() += 1;
                }
                counts
                    .into_iter()
                    .map(|(it, count)| found(it, it, count))
                    .collect()
            }
            UNDER => {
                let mut counts: HashMap<u64, usize> = HashMap::new();
                for parent in content().filter_map(|it| it.parent) {
                    *counts.entry(parent).or_default() += 1;
                }
                let parents = counts.into_iter().filter_map(|(id, count)| {
                    let it = known.get(id)?;
                    Some(found(title_under(known, it), id.to_string(), count))
                });
                parents.collect()
            }
            _ => Vec::new(),
        };
        all.sort_by_cached_key(|it| {
            let name = it.choice.as_ref().map(|it| it.name.to_lowercase());
            (name, it.count)
        });
        all
    }
}

/// Two pages in two spaces often have the same title.
fn title_under(known: &Known, it: &Content) -> String {
    match known.space(it.space) {
        Some(space) => format!("{} ({})", it.title, space.name),
        None => it.title.clone(),
    }
}

/// Fills in the titles of pages, which aren't stored with a search because this person can lose the
/// right to see them.
pub fn with_titles(search: &mut find::Filters, known: &Known) {
    let under = search.fields.iter_mut().filter(|it| it.field == UNDER);
    for filter in under {
        let (Test::Any(all) | Test::NoneOf(all)) = &mut filter.test else {
            continue;
        };
        for it in all.iter_mut().flatten() {
            let id = it.ids.first().and_then(|it| it.parse().ok());
            let page = id.and_then(|id| known.get(id));
            it.name = match page {
                Some(page) => title_under(known, page),
                None if !known.is_whole => "A page that isn't copied yet".into(),
                None => "A page you can't see".into(),
            };
        }
    }
}

/// Takes them out again.
pub fn without_titles(search: &mut find::Filters) {
    let under = search.fields.iter_mut().filter(|it| it.field == UNDER);
    for filter in under {
        if let Test::Any(all) | Test::NoneOf(all) = &mut filter.test {
            all.iter_mut().flatten().for_each(|it| it.name.clear());
        }
    }
}

impl Offers for FromCopy {
    fn fields(&self, cx: &App) -> Vec<FilterOn> {
        FIELDS.iter().map(|(id, ..)| self.field(id, cx)).collect()
    }

    fn field(&self, id: &str, _: &App) -> FilterOn {
        let found = FIELDS.iter().find(|(it, ..)| *it == id);
        FilterOn {
            id: id.into(),
            name: found.map_or(id, |(_, name, _)| name).into(),
            control: found.map_or(Control::Choices, |(.., control)| *control),
        }
    }

    fn options(&self, field: &str, _: Option<&Test>, cx: &App) -> Vec<Found> {
        let finder = self.finder.read(cx);
        let known = finder.known();
        known.map_or(Vec::new(), |it| self.choices(field, it, &finder.me))
    }

    fn look(&self, _: &str, _: &str, _: &App) -> Look {
        Look::Plain
    }

    fn has_count(&self, _: &str, id: &str) -> bool {
        // Only Confluence knows them, and a 0 would say that there are none.
        id != "comment"
    }

    fn me(&self, _: &App) -> String {
        CURRENT_USER.into()
    }

    fn week_start(&self, _: &App) -> Weekday {
        let store = self.jira.store.borrow();
        let start = store.as_ref().and_then(|it| it.week_start().ok().flatten());
        start.unwrap_or(Weekday::Mon)
    }
}
