//! Works out the macros of a page from the local copy, the way Confluence would. What Jirst can't
//! work out goes to Confluence, one macro at a time, see [`Converter`].
//!
//! What Confluence really does is measured, and written down in `macros/recorded.json`. The help
//! pages are wrong about several of these.

pub(crate) mod chart;
pub mod conditions;
mod contents;
mod convert;
mod database;
mod files;
mod formatting;
pub mod forms;
mod jira;
mod labels;
mod links;
mod lists;
mod out;
mod params;
mod people;
pub(super) mod preview;
mod report;
mod reuse;
mod site;
mod synced;
mod tasks;

#[cfg(test)]
mod tests;

use std::{
    cell::{Cell as StdCell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};

use serde_json::Value;

pub(super) use self::convert::{PATIENCE, convert};
pub(crate) use self::preview::start_of;
pub use self::{
    chart::{Chart, LegendAt, Series, Setup, Shape, Side, written},
    contents::{Bullet, Contents, Flat, Heading, Place},
    convert::{Converter, Kept, NoResult, Reach, keep, kept},
    database::{Inside, Part as DatabasePart, database_of, is_database},
    files::{Gallery, Picture, Web, is_about_files},
    jira::{Work, WorkAsked, is_about_work, is_work_list, list_of},
    links::{LinkTo, Linked, link_of},
    lists::{SearchBox, Shows, Within, of_starred_spaces, search, with_more},
    out::{
        Cell, Entry, Happened, Key, Label, LabelList, Listing, Out, Pages, People, Person, Row,
        Someone, Table, TableRow, compare,
    },
    params::Params,
    reuse::{CUT, Reused},
    synced::{SyncedSource, synced_source},
    tasks::{TaskNews, TaskReport, TaskTable, task_report},
};
use self::{reuse::Taken, site::Site};
use super::{Content, FilesOf, Store, Text, cql};
use crate::{adf::Macro, site::SiteUrl, store::StoreError};

/// The macros that Jirst works out, one line per file.
const FILES: &[File] = &[
    contents::FILE,
    lists::FILE,
    formatting::FILE,
    chart::FILE,
    jira::FILE,
    reuse::FILE,
    report::FILE,
    people::FILE,
    labels::FILE,
    files::FILE,
    tasks::FILE,
];

struct File {
    about: &'static [About],
    work_out: fn(&Macro, &Params, &Around) -> Result<Out, StoreError>,
}

/// A macro that Jirst knows.
#[derive(Clone, Copy, Debug)]
pub struct About {
    pub key: &'static str,
    pub name: &'static str,
    pub group: Group,
    pub params: &'static [Param],
    /// Whether someone can still put a new one in a page. Confluence keeps the others working.
    pub can_insert: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// To find the way in a page or a space.
    Navigation,
    /// Lists of content.
    Content,
    Formatting,
    /// Charts, and work items of Jira.
    Data,
}

/// Something to choose for a macro.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    /// As it is in the page. Empty for the one without a name.
    pub name: &'static str,
    /// Names that older pages have for it.
    pub old: &'static [&'static str],
    pub label: &'static str,
    pub kind: ParamKind,
    /// What Confluence does without it. Empty when that is nothing.
    pub default: &'static str,
    pub required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamKind {
    Text,
    /// Several can be given, with commas.
    Labels,
    Number {
        most: Option<u64>,
    },
    /// `true` or `false`.
    Switch,
    /// Each with the words for it.
    Choice(&'static [(&'static str, &'static str)]),
    /// Several of these, with commas.
    Several(&'static [(&'static str, &'static str)]),
    /// A title, or `KEY:Title` for one in another space.
    Page,
    Space,
    /// Keys and words such as `@self`, with commas.
    Spaces,
    /// Keys and `currentSpace()`, with commas.
    SpaceKeys,
    /// Ids of pages and blog posts, with commas.
    Pages,
    /// Account ids, with commas.
    People,
    /// Such as `31-12-2026`.
    Day,
    Cql,
    /// Such as `3d` or `2h 30m`.
    Period,
    Colour,
    /// A pattern that has to fit the whole text.
    Pattern,
}

const fn param(name: &'static str, label: &'static str, kind: ParamKind) -> Param {
    Param {
        name,
        old: &[],
        label,
        kind,
        default: "",
        required: false,
    }
}

impl Param {
    const fn or(self, default: &'static str) -> Param {
        Param { default, ..self }
    }

    const fn old(self, old: &'static [&'static str]) -> Param {
        Param { old, ..self }
    }

    const fn required(self) -> Param {
        Param {
            required: true,
            ..self
        }
    }
}

/// Every macro that Jirst works out itself. The others are [`Out::Ask`].
pub fn known() -> impl Iterator<Item = &'static About> {
    FILES.iter().flat_map(|file| file.about)
}

/// The space that a name was used in, the name, and what has it.
type Titles = HashMap<(u64, String), Option<u64>>;

/// Where a macro is, and who looks at it. All macros of a page can share one, because it reads the
/// list of content only once.
pub struct Around<'a> {
    pub page: u64,
    /// The text that is on the screen, when that isn't the one of the copy, such as a draft.
    pub doc: Option<&'a Value>,
    pub store: &'a Store,
    /// Also who looks. The space in it doesn't count: that is the one of the page.
    pub now: &'a cql::Now,
    pub site: &'a SiteUrl,
    all: Rc<OnceCell<Site>>,
    here: OnceCell<Option<Content>>,
    text: OnceCell<Option<Text>>,
    texts: Rc<OnceCell<HashSet<u64>>>,
    /// The page itself, and then what was taken from other pages to get here.
    taken: Vec<Taken>,
    /// What was found for the name of a page in a space.
    titles: Rc<RefCell<Titles>>,
    /// How many blocks can still come from other pages.
    left: Rc<StdCell<usize>>,
    /// Whether there were more than that.
    is_cut: Rc<StdCell<bool>>,
    /// Whose files have labels that a macro is about, and whether the copy lacks some.
    labels: Rc<RefCell<HashMap<FilesOf, bool>>>,
}

impl<'a> Around<'a> {
    pub fn new(
        page: u64,
        doc: Option<&'a Value>,
        store: &'a Store,
        now: &'a cql::Now,
        site: &'a SiteUrl,
    ) -> Around<'a> {
        Around {
            page,
            doc,
            store,
            now,
            site,
            all: Rc::default(),
            here: OnceCell::new(),
            text: OnceCell::new(),
            texts: Rc::default(),
            taken: vec![Taken::Page(page)],
            titles: Rc::default(),
            left: Rc::default(),
            is_cut: Rc::default(),
            labels: Rc::default(),
        }
    }

    /// Whose labels of files mattered to [`work_out`], and whether the copy lacks some. Sync never
    /// hears that one changed, so someone has to ask Confluence.
    pub fn labels_of(&self) -> HashMap<FilesOf, bool> {
        self.labels.borrow().clone()
    }

    /// So many blocks can come from other pages now.
    fn may_take(&self, blocks: usize) {
        self.left.set(blocks);
        self.is_cut.set(false);
    }

    /// For the macros in what is taken from another page.
    fn on(&self, what: Taken) -> Around<'a> {
        let mut taken = self.taken.clone();
        let page = what.page();
        taken.push(what);
        Around {
            all: self.all.clone(),
            texts: self.texts.clone(),
            titles: self.titles.clone(),
            left: self.left.clone(),
            is_cut: self.is_cut.clone(),
            labels: self.labels.clone(),
            taken,
            ..Around::new(page, None, self.store, self.now, self.site)
        }
    }

    fn all(&self) -> Result<&Site, StoreError> {
        once(&self.all, || Site::read(self.store))
    }

    /// What has its text in the copy. Only a filter needs it.
    fn texts(&self) -> Result<&HashSet<u64>, StoreError> {
        once(&self.texts, || self.store.with_texts())
    }

    /// The page itself. `None` when it isn't in the copy.
    fn here(&self) -> Result<Option<&Content>, StoreError> {
        Ok(once(&self.here, || self.store.content(self.page))?.as_ref())
    }

    /// `None` when Jirst doesn't have it yet.
    fn doc(&self) -> Result<Option<&Value>, StoreError> {
        if self.doc.is_some() {
            return Ok(self.doc);
        }
        let text = once(&self.text, || self.store.text(self.page))?;
        Ok(text.as_ref().map(|text| &text.doc))
    }

    fn cql(&self) -> Result<cql::Now, StoreError> {
        Ok(cql::Now {
            at: self.now.at,
            zone: self.now.zone,
            me: self.now.me.clone(),
            week_start: self.now.week_start,
            space: self.here()?.map(|it| it.space),
        })
    }
}

fn once<T>(
    cell: &OnceCell<T>,
    read: impl FnOnce() -> Result<T, StoreError>,
) -> Result<&T, StoreError> {
    if let Some(it) = cell.get() {
        return Ok(it);
    }
    let it = read()?;
    Ok(cell.get_or_init(|| it))
}

/// What Confluence would show for a macro. It reads the local copy, so call it outside the thread
/// of the screen.
pub fn work_out(it: &Macro, around: &Around) -> Result<Out, StoreError> {
    if it.is_chart() {
        return chart::of_table(it, around);
    }
    if it.app == jira::LIST {
        return Ok(jira::of_card(it, around.site));
    }
    if is_database(it) {
        return database::of_card(it, around);
    }
    if links::is_link(it) {
        return links::of_card(it, around);
    }
    if let Some(out) = files::of_drive(it, around) {
        return Ok(out);
    }
    // An app can have a macro with the same name.
    if it.app != CORE {
        return Ok(Out::Ask);
    }
    for file in FILES {
        if let Some(about) = file.about.iter().find(|about| about.key == it.key) {
            return (file.work_out)(it, &Params::new(it, about), around);
        }
    }
    Ok(Out::Ask)
}

/// The app that Confluence's own macros are from.
pub(super) const CORE: &str = "com.atlassian.confluence.macro.core";
