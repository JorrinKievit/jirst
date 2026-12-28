//! Lists of content, and the boxes that search it.

use std::{
    cmp::{Ordering, Reverse},
    collections::HashSet,
};

use chrono::{DateTime, Utc};

use super::{
    About, Around, Cell, Entry, File, Group, Happened, Listing, Out, Pages, Param, ParamKind as Is,
    Params, Person, Row, Table, TableRow, param,
    params::{Kinds, Labels, page, parts, since, spaces},
    preview::{Preview, preview},
    site::{Asked, Site},
};
use crate::{
    adf::Macro,
    query::{Choice, FieldFilter, Test},
    search::fold,
    store::StoreError,
    wiki::{
        Content, Kind, Space, cql,
        find::{self, Filters, Sort},
        links::link_to,
    },
};

const PREVIEW: Param = param(
    "excerptType",
    "Display preview",
    Is::Choice(&[
        ("none", "None"),
        ("rich content", "Content preview"),
        ("simple", "Excerpt preview"),
    ]),
)
.or("none");
const REVERSE: Param = param("reverse", "Reverse order", Is::Switch).or("false");
const WIDTH: Param = param("width", "List width", Is::Text).or("100%");
const PICTURES: Param = param("showProfilePic", "Show profile pictures", Is::Switch).or("false");
const BY_DATE: Is = Is::Choice(&[
    ("title", "Title"),
    ("creation", "Created"),
    ("modified", "Modified"),
]);
const UPDATES: Is = Is::Several(&[
    ("page", "Pages and live docs"),
    ("blogpost", "Blog posts"),
    ("comment", "Comments"),
    ("attachment", "Attachments"),
]);

const fn most(name: &'static str, label: &'static str, most: u64) -> Param {
    param(name, label, Is::Number { most: Some(most) })
}

const fn about(
    key: &'static str,
    name: &'static str,
    can_insert: bool,
    params: &'static [Param],
) -> About {
    About {
        key,
        name,
        group: Group::Content,
        params,
        can_insert,
    }
}

pub(super) const FILE: File = File {
    about: &[
        about(
            "children",
            "Child items",
            true,
            &[
                param("page", "Parent item", Is::Page),
                param("all", "Show all levels", Is::Switch).or("false"),
                most("depth", "Max number of levels", 9),
                param("first", "Max number in list", Is::Number { most: None }),
                param("sort", "Sort order", BY_DATE),
                REVERSE,
                param(
                    "style",
                    "List style",
                    Is::Choice(&[
                        ("h1", "H1"),
                        ("h2", "H2"),
                        ("h3", "H3"),
                        ("h4", "H4"),
                        ("h5", "H5"),
                        ("h6", "H6"),
                    ]),
                ),
                PREVIEW,
            ],
        ),
        about(
            "pagetree",
            "Content tree",
            true,
            &[
                param("root", "Root content", Is::Page).or("@home"),
                param("spaces", "Space", Is::Space).old(&["space"]),
                param(
                    "sort",
                    "Sort content by",
                    Is::Choice(&[
                        ("position", "Position"),
                        ("natural", "Title, with numbers in order"),
                        ("bitwise", "Title"),
                        ("creation", "Created"),
                        ("modified", "Modified"),
                    ]),
                )
                .or("position"),
                REVERSE,
                param("excerpt", "Include excerpts", Is::Switch).or("false"),
                param("searchBox", "Include search box", Is::Switch).or("false"),
                param(
                    "expandCollapseAll",
                    "Show expand and collapse links",
                    Is::Switch,
                )
                .or("false"),
                param("startDepth", "Tree depth", Is::Number { most: None }).or("1"),
            ],
        ),
        about(
            "contentbylabel",
            "Filter by label",
            true,
            &[
                param("cql", "Filters", Is::Cql).required(),
                param("title", "List title", Is::Text),
                param("sort", "Sort order", BY_DATE),
                REVERSE,
                PREVIEW,
                most("max", "Max number in list", 500)
                    .old(&["maxResults"])
                    .or("15"),
                param("showLabels", "Display labels", Is::Switch).or("true"),
                param("showSpace", "Display space name", Is::Switch).or("true"),
            ],
        ),
        about(
            "content-report-table",
            "Content report table",
            true,
            &[
                param("labels", "Labels", Is::Labels).required(),
                param("spaces", "Spaces", Is::Spaces),
                param(
                    "sort",
                    "Sort by",
                    Is::Choice(&[
                        ("Page modified", "Modified"),
                        ("Page created", "Created"),
                        ("Page title", "Title"),
                    ]),
                )
                .or("Page modified"),
                param("reverse", "Reverse order", Is::Switch).or("true"),
                param("showCommentsCount", "Show number of comments", Is::Switch).or("false"),
                param("showLikesCount", "Show number of likes", Is::Switch).or("false"),
                param(
                    "maxResults",
                    "Maximum number of pages",
                    Is::Number { most: None },
                )
                .or("20"),
            ],
        ),
        about(
            "blog-posts",
            "Blog posts",
            true,
            &[
                param(
                    "content",
                    "Content to display",
                    Is::Choice(&[
                        ("titles", "Titles"),
                        ("excerpts", "Excerpts"),
                        ("entire", "Entire posts"),
                    ]),
                )
                .or("entire")
                .required(),
                param("time", "Time frame", Is::Period),
                param("labels", "Labels", Is::Labels).old(&["label"]),
                param("author", "Authors", Is::People),
                param("spaces", "Spaces", Is::Spaces)
                    .old(&["space"])
                    .or("@self"),
                param(
                    "max",
                    "Maximum number of blog posts",
                    Is::Number { most: None },
                )
                .old(&["maxResults"])
                .or("15"),
                param("sort", "Sort by", BY_DATE),
                REVERSE,
            ],
        ),
        about(
            "recently-updated",
            "Recent updates",
            true,
            &[
                param("spaces", "Space", Is::Spaces)
                    .old(&["space"])
                    .or("@self"),
                param("types", "Include in list", UPDATES).old(&["type"]),
                most("max", "Max number of updates", 200)
                    .old(&["maxResults"])
                    .or("15"),
                param(
                    "theme",
                    "List style",
                    Is::Choice(&[
                        ("concise", "Title and user name"),
                        ("sidebar", "Title"),
                        ("social", "User name and profile picture"),
                    ]),
                )
                .or("concise"),
                param("author", "Filter by user", Is::People),
                param("labels", "Filter by label", Is::Labels).old(&["label"]),
                WIDTH,
                PICTURES,
                param("hideHeading", "Hide list header", Is::Switch).or("false"),
            ],
        ),
        about(
            "recently-updated-dashboard",
            "Recently updated dashboard",
            false,
            &[
                param("spaces", "Spaces", Is::Spaces).or("@self"),
                param("types", "Include these content types only", UPDATES),
                param("labels", "Labels", Is::Labels),
                param("users", "Users", Is::People),
                WIDTH,
                PICTURES,
            ],
        ),
        about(
            "content-by-user",
            "Content by user",
            false,
            &[
                param("author", "User", Is::People).required(),
                param("spaces", "Spaces", Is::Spaces)
                    .old(&["space", "spaceKey"])
                    .or("@all"),
                most("max", "Maximum number of results", 500)
                    .old(&["maxResults"])
                    .or("15"),
            ],
        ),
        about("favpages", "Favourite pages", false, &[]),
        about("index", "Page index", false, &[]),
        about(
            "navmap",
            "Navigation map",
            false,
            &[
                param("", "Label", Is::Text).required(),
                param("title", "Map title", Is::Text),
                param(
                    "wrapAfter",
                    "Number of cells per row",
                    Is::Number { most: None },
                )
                .or("5"),
                param("cellWidth", "Cell width in pixels", Is::Text).or("90"),
                param("cellHeight", "Cell height in pixels", Is::Text).or("60"),
            ],
        ),
        about(
            "search",
            "Search results",
            false,
            &[
                param("query", "Search terms", Is::Text).required(),
                param(
                    "maxLimit",
                    "Maximum number of results",
                    Is::Number { most: None },
                )
                .or("10"),
                param("spacekey", "Restrict to this space", Is::Space).old(&["key"]),
                param(
                    "type",
                    "Content type",
                    Is::Choice(&[
                        ("page", "Pages"),
                        ("blogpost", "Blog posts"),
                        ("comment", "Comments"),
                        ("attachment", "Attachments"),
                        ("userinfo", "Profiles"),
                        ("spacedesc", "Space descriptions"),
                    ]),
                ),
                param("lastModified", "Last modified", Is::Period),
                param("contributor", "Restrict to this user", Is::People),
            ],
        ),
        about(
            "livesearch",
            "Live search",
            true,
            &[
                param("spaceKey", "Restrict to this space", Is::Space),
                param("labels", "Restrict to labels", Is::Labels),
                param(
                    "size",
                    "Size",
                    Is::Choice(&[("medium", "Medium"), ("large", "Large")]),
                )
                .or("medium"),
                param("placeholder", "Placeholder text", Is::Text).or("Search"),
                param(
                    "type",
                    "Type",
                    Is::Choice(&[
                        ("all", "All"),
                        ("page", "Pages"),
                        ("blogpost", "Blog posts"),
                        ("comment", "Comments"),
                        ("spacedesc", "Space descriptions"),
                    ]),
                )
                .or("all"),
                param(
                    "additional",
                    "Below each result",
                    Is::Choice(&[
                        ("space name", "Space name"),
                        ("page excerpt", "Excerpt"),
                        ("none", "Nothing"),
                    ]),
                )
                .or("space name"),
            ],
        ),
        about(
            "pagetreesearch",
            "Page tree search",
            true,
            &[param("rootPage", "Name of root page", Is::Page).old(&["root"])],
        ),
    ],
    work_out,
};

pub(super) const COPYING: &str = "Jirst is still copying Confluence, so this can miss some.";
const NO_FILES: &str = "Files aren't in this list.";
const FILES_WITH_LABELS: &str =
    "Jirst doesn't know the labels of files, so a file can still have this label.";
const FEW_TEXTS: &str = "Only the first 500 show a part of their text.";
const COPYING_FEW_TEXTS: &str = "Jirst is still copying Confluence, so this can miss some. Only \
                                 the first 500 show a part of their text.";
const FILES_OF: &str = "Files aren't in this list, because Jirst doesn't know who added them.";
const NOT_SEARCHED: &str = "Comments and files aren't in this list.";
/// More previews than this would read too many texts for one macro.
const PREVIEWS: usize = 500;

/// A box to search with.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchBox {
    pub placeholder: String,
    pub large: bool,
    /// Only in this space, by its id and name.
    pub space: Option<(u64, String)>,
    /// Only below this page, by its id and title.
    pub under: Option<(u64, String)>,
    /// Only with one of these.
    pub labels: Vec<String>,
    /// Only this kind, in the words of Confluence, such as `page`.
    pub kind: Option<String>,
    pub shows: Shows,
}

/// What stands below a result of a [`SearchBox`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shows {
    Nothing,
    Space,
    Excerpt,
}

impl SearchBox {
    pub(super) fn words(&self) -> String {
        match (&self.under, &self.space) {
            (Some((_, title)), _) => format!("Search below {title}"),
            (_, Some((_, name))) => format!("Search in {name}"),
            _ => "Search".into(),
        }
    }
}

/// Where to search from a page.
pub enum Within<'a> {
    Box(&'a SearchBox),
    /// Only these, such as what is in a content tree.
    These(&'a HashSet<u64>),
}

/// How many results show while someone types.
const RESULTS: usize = 20;

/// What a search box finds, best first. The last word can be half typed.
pub fn search(within: &Within, typed: &str, around: &Around) -> Result<Out, StoreError> {
    let site = around.all()?;
    // Nobody chose anything for the list of results.
    let nothing = Macro::of(&serde_json::Value::Null);
    let on = On {
        params: &Params::new(&nothing, &FILE.about[0]),
        around,
        site,
        here: around.here()?.map(|it| it.space),
    };
    let below;
    let (ids, space, labels, kinds, shows, kind) = match within {
        Within::These(ids) => {
            let labels = Labels::default();
            (
                Some(*ids),
                None,
                labels,
                Kind::ALL.to_vec(),
                Shows::Nothing,
                None,
            )
        }
        Within::Box(it) => {
            let kind = it.kind.as_deref();
            let kinds = match kind {
                None => Kind::ALL.to_vec(),
                Some("page") => vec![Kind::Page],
                Some("blogpost") => vec![Kind::Blog],
                Some(_) => {
                    let why = "Jirst can only search in pages and blog posts here.";
                    return Ok(Out::Problem(why.into()));
                }
            };
            let ids = it.under.as_ref().map(|(id, _)| {
                let all = walk(site, site.below(*id), None, |_| ());
                all.into_iter().map(|(_, it)| it.id).collect::<HashSet<_>>()
            });
            below = ids;
            let labels = Labels::any_of(&it.labels.join(","));
            let space = it.space.as_ref().map(|it| it.0);
            (below.as_ref(), space, labels, kinds, it.shows, kind)
        }
    };
    let hits = around.store.words(typed)?;
    let mut unknown_labels = false;
    let fits = |it: &&Content| {
        let fit = labels.fit(it);
        unknown_labels |= fit.is_none();
        ids.is_none_or(|ids| ids.contains(&it.id))
            && space.is_none_or(|space| it.space == space)
            && kinds.contains(&it.kind)
            && fit == Some(true)
    };
    let found = hits.iter().filter_map(|hit| site.get(hit.id));
    let mut found: Vec<&Content> = found.filter(fits).take(RESULTS + 1).collect();
    let more = found.len() > RESULTS;
    found.truncate(RESULTS);
    let like = Like {
        name: format!("Results for {}", typed.trim()),
        listing: Listing::Bullets,
        preview: match shows {
            Shows::Excerpt => Preview::Top,
            _ => Preview::None,
        },
        space: shows == Shows::Space,
        labels: false,
    };
    let mut pages = on.pages(like, found.into_iter().map(|it| (0, it)))?;
    pages.more = more;
    let is_whole = around.store.texts_complete()? && !unknown_labels;
    pages.gaps = pages.gaps.or(match (is_whole, within, kind) {
        (false, ..) => Some(COPYING),
        (true, Within::Box(_), None) => Some(NOT_SEARCHED),
        _ => None,
    });
    pages.empty = "Nothing has these words.";
    Ok(Out::Pages(pages))
}

/// The same list with more in it, for the ones that have "Show more" in Confluence.
pub fn with_more(it: &Macro) -> Option<Macro> {
    let about = FILE.about.iter().find(|about| about.key == it.key)?;
    let is_long =
        it.app == super::CORE && matches!(about.key, "recently-updated" | "content-by-user");
    let now = Params::new(it, about).number("max").filter(|_| is_long)?;
    let most = about.params.iter().find(|it| it.name == "max")?;
    let Is::Number { most: Some(most) } = most.kind else {
        return None;
    };
    let more = (now * 2).min(most as usize);
    // An older name gives way to this one.
    (now < more).then(|| with(it, "max", &more.to_string()))
}

/// The dashboard with the updates of the spaces that this person starred. `None` for another macro.
pub fn of_starred_spaces(it: &Macro) -> Option<Macro> {
    let is_dashboard = it.app == super::CORE && it.key == "recently-updated-dashboard";
    is_dashboard.then(|| with(it, "spaces", "@favorite"))
}

/// The same macro with another choice.
pub(super) fn with(it: &Macro, name: &str, value: &str) -> Macro {
    let mut it = it.clone();
    it.params.text.insert(name.into(), value.into());
    it
}

fn work_out(it: &Macro, params: &Params, around: &Around) -> Result<Out, StoreError> {
    let on = On::new(params, around)?;
    match &*it.key {
        "children" => on.children(),
        "pagetree" => on.tree(),
        "contentbylabel" => on.by_label(),
        "content-report-table" => on.report(),
        "blog-posts" => on.posts(),
        "recently-updated" => on.recent(),
        "recently-updated-dashboard" => on.dashboard(),
        "content-by-user" => on.by_user(),
        "favpages" => on.starred(),
        "index" => on.index(),
        "navmap" => on.map(),
        "search" => on.search(),
        "livesearch" => on.search_box(),
        _ => on.search_below(),
    }
}

/// What the macros that look through the copy share.
pub(super) struct On<'a> {
    pub params: &'a Params<'a>,
    pub around: &'a Around<'a>,
    pub site: &'a Site,
    /// The space of the page.
    pub here: Option<u64>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Order {
    /// Of the content tree.
    Tree,
    Title,
    /// Capitals first.
    Bitwise,
    /// `title2` before `title10`.
    Natural,
    Created,
    Changed,
}

pub(super) fn sort(all: &mut [&Content], by: Order, reverse: bool) {
    match by {
        Order::Tree => {}
        Order::Title => all.sort_by_cached_key(|it| fold(&it.title)),
        Order::Bitwise => all.sort_by(|a, b| a.title.cmp(&b.title)),
        Order::Natural => {
            // Folding is slow, so once for each.
            let mut keys: Vec<_> = all.iter().map(|it| (fold(&it.title), *it)).collect();
            keys.sort_by(|a, b| natural(&a.0, &b.0));
            for (to, (_, it)) in all.iter_mut().zip(keys) {
                *to = it;
            }
        }
        Order::Created => all.sort_by_key(|it| it.made),
        Order::Changed => all.sort_by_key(|it| it.changed()),
    }
    if reverse {
        all.reverse();
    }
}

/// Compares runs of digits as numbers.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        let digits = |it: &str| it.find(|c: char| !c.is_ascii_digit()).unwrap_or(it.len());
        let (first, second) = (digits(a), digits(b));
        if first > 0 && second > 0 {
            let (x, y) = (&a[..first], &b[..second]);
            let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
            let order = x.len().cmp(&y.len()).then(x.cmp(y));
            if order.is_ne() {
                return order;
            }
            (a, b) = (&a[first..], &b[second..]);
            continue;
        }
        match (a.chars().next(), b.chars().next()) {
            (Some(x), Some(y)) if x == y => {
                (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
            }
            (x, y) => return x.cmp(&y),
        }
    }
}

/// These and what is below them with their levels, down to so many levels. Without calling itself,
/// because a tree can be very deep, and each once, because two pages can be each other's parent
/// while a move is halfway.
fn walk<'a>(
    site: &'a Site,
    top: Vec<&'a Content>,
    depth: Option<usize>,
    order: impl Fn(&mut Vec<&'a Content>),
) -> Vec<(usize, &'a Content)> {
    let mut seen = HashSet::new();
    let mut next: Vec<_> = top.into_iter().rev().map(|it| (0, it)).collect();
    let mut all = Vec::new();
    while let Some((level, it)) = next.pop() {
        if !seen.insert(it.id) {
            continue;
        }
        all.push((level, it));
        if depth.is_none_or(|depth| level + 1 < depth) {
            let mut below = site.below(it.id);
            order(&mut below);
            next.extend(below.into_iter().rev().map(|it| (level + 1, it)));
        }
    }
    all
}

/// The parts of a list of content that differ.
struct Like {
    name: String,
    listing: Listing,
    preview: Preview,
    space: bool,
    labels: bool,
}

/// What a filter finds.
pub(super) struct Found<'a> {
    /// The labels that it is about.
    pub name: String,
    pub all: Vec<&'a Content>,
    gaps: Option<&'static str>,
    empty: &'static str,
}

impl<'a> On<'a> {
    pub fn new(params: &'a Params<'a>, around: &'a Around<'a>) -> Result<On<'a>, StoreError> {
        Ok(On {
            params,
            around,
            site: around.all()?,
            here: around.here()?.map(|it| it.space),
        })
    }

    /// A page or blog post by what a macro calls it. Its title, with the key of another space in
    /// front, or a blog post by its day.
    pub fn page(&self, name: &str) -> Result<Option<Content>, StoreError> {
        let store = self.around.store;
        let Some(here) = self.here else {
            return Ok(None);
        };
        // Looking for a title reads all titles of the space, and pages that show pages ask for the
        // same ones.
        let key = (here, name.to_string());
        let known = self.around.titles.borrow().get(&key).copied();
        let found = match known {
            Some(found) => found,
            None => {
                let found = store.shown_by(name, here)?;
                self.around.titles.borrow_mut().insert(key, found);
                found
            }
        };
        let content = found.map(|id| store.content(id)).transpose()?;
        Ok(content.flatten())
    }

    pub fn person(&self, id: Option<&str>) -> Result<Option<Person>, StoreError> {
        let Some(id) = id else {
            return Ok(None);
        };
        Ok(Some(Person {
            name: self.around.store.person(id)?,
            id: id.into(),
        }))
    }

    /// Empty when it has none.
    pub fn address(&self, it: &Content) -> String {
        let key = self.site.space(it.space).map_or("", |it| &it.key);
        let link = link_to(self.around.site, key, it, None, None);
        link.map(String::from).unwrap_or_default()
    }

    fn row(&self, it: &Content) -> Row {
        Row {
            id: it.id,
            kind: it.kind,
            live: it.live,
            emoji: it.extras.as_ref().and_then(|it| it.emoji.clone()),
            title: it.title.clone(),
            entry: Entry::Content,
            level: 0,
            address: self.address(it),
            space: None,
            labels: Vec::new(),
            by: None,
            at: None,
            happened: None,
            preview: Some(Vec::new()),
            group: None,
        }
    }

    fn pages<'b>(
        &self,
        like: Like,
        all: impl IntoIterator<Item = (usize, &'b Content)>,
    ) -> Result<Pages, StoreError> {
        let mut rows = Vec::new();
        for (level, it) in all {
            let mut row = self.row(it);
            row.level = level;
            if like.space {
                row.space = self.site.space(it.space).map(|it| it.name.clone());
            }
            if like.labels {
                row.labels = it
                    .extras
                    .as_ref()
                    .map_or(Vec::new(), |it| it.labels.clone());
            }
            let has_text = matches!(it.kind, Kind::Page | Kind::Blog);
            row.preview = match rows.len() < PREVIEWS || like.preview == Preview::None {
                true if has_text => preview(it.id, like.preview, self.around)?,
                true => Some(Vec::new()),
                false => None,
            };
            rows.push(row);
        }
        let count = rows.len();
        Ok(Pages {
            title: None,
            name: like.name,
            listing: like.listing,
            rows,
            more: false,
            gaps: match (
                self.is_whole(),
                like.preview != Preview::None && count > PREVIEWS,
            ) {
                (true, false) => None,
                (true, true) => Some(FEW_TEXTS),
                (false, false) => Some(COPYING),
                (false, true) => Some(COPYING_FEW_TEXTS),
            },
            empty: "There is nothing to show.",
        })
    }

    fn preview(&self) -> Preview {
        match self.params.get("excerptType") {
            "simple" => Preview::Excerpt,
            "rich content" => Preview::Top,
            // From before there were two kinds.
            _ if self.params.is_on("excerpt") => Preview::Excerpt,
            _ => Preview::None,
        }
    }

    /// Of a list that isn't a tree.
    fn order(&self) -> Option<Order> {
        match self.params.chosen("sort")? {
            "title" => Some(Order::Title),
            "creation" => Some(Order::Created),
            "modified" => Some(Order::Changed),
            _ => None,
        }
    }

    pub fn no_page(&self, title: &str) -> Out {
        // Confluence doesn't tell these apart either.
        Out::Problem(format!(
            "There is no page called “{title}” here, or you can't see it."
        ))
    }

    fn children(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let (name, mut top) = match params.chosen("page") {
            Some("/") => {
                let mut top = self
                    .here
                    .map(|here| self.site.top(here))
                    .unwrap_or_default();
                top.retain(|it| it.kind == Kind::Page);
                ("Pages at the top of this space".into(), top)
            }
            Some(title) => match page(title, self.site, self.here) {
                Some(it) => (format!("Pages below {}", it.title), self.site.below(it.id)),
                None => return Ok(self.no_page(title)),
            },
            None => {
                if self.around.here()?.is_some_and(|it| it.kind == Kind::Blog) {
                    let why = "A blog post has no pages below it.";
                    return Ok(Out::Problem(why.into()));
                }
                let below = self.site.below(self.around.page);
                ("Pages below this one".into(), below)
            }
        };
        let (order, reverse) = (self.order().unwrap_or(Order::Tree), params.is_on("reverse"));
        sort(&mut top, order, reverse);
        // Only the first level counts for the number in the list.
        let first = params.number("first").unwrap_or(usize::MAX);
        let more = top.len() > first;
        top.truncate(first);
        let depth = match params.chosen("depth") {
            Some(depth) => match depth.parse() {
                Ok(0) => None,
                Ok(depth) => Some(depth),
                Err(_) => Some(1),
            },
            None if params.is_on("all") => None,
            None => Some(1),
        };
        let all = walk(self.site, top, depth, |all| sort(all, order, reverse));
        let style = params.chosen("style").and_then(|it| it.strip_prefix('h'));
        let level = style.and_then(|it| it.parse().ok());
        let level = level.filter(|level| (1..=6).contains(level));
        let preview = self.preview();
        let like = Like {
            name,
            listing: level.map_or(Listing::Bullets, Listing::Headings),
            preview,
            space: false,
            labels: false,
        };
        let mut pages = self.pages(like, all)?;
        if preview == Preview::Excerpt {
            // Here it is the first line, unlike in the other lists.
            let previews = pages.rows.iter_mut().filter_map(|it| it.preview.as_mut());
            previews.for_each(|it| it.truncate(1));
        }
        pages.more = more;
        pages.empty = match params.chosen("page") {
            Some("/") => "There are no pages at the top of this space.",
            Some(_) => "There are no pages below that one.",
            None => "There are no pages below this one.",
        };
        Ok(Out::Pages(pages))
    }

    fn tree(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let space = match params.chosen("spaces") {
            Some(key) => {
                let found = spaces(key, &self.site.spaces, self.here);
                let Some(space) = found.into_iter().min() else {
                    return Ok(self.no_space(key));
                };
                Some(space)
            }
            None => self.here,
        };
        let below = |id: Option<u64>| match (id, space) {
            (Some(id), _) => self.site.below(id),
            (None, Some(space)) => self.site.top(space),
            (None, None) => Vec::new(),
        };
        let this = self.around.here()?;
        let mut top = match params.get("root") {
            "@home" => {
                let home = space
                    .and_then(|it| self.site.space(it))
                    .and_then(|it| it.home);
                below(home.filter(|it| self.site.get(*it).is_some()))
            }
            "@self" => self.site.below(self.around.page),
            "@parent" => below(this.and_then(|it| it.parent)),
            "@none" => below(None),
            title => match page(title, self.site, space) {
                Some(it) => below(Some(it.id)),
                None => return Ok(self.no_page(title)),
            },
        };
        let order = match params.get("sort") {
            "bitwise" => Order::Bitwise,
            "natural" => Order::Natural,
            "creation" => Order::Created,
            "modified" => Order::Changed,
            _ => Order::Tree,
        };
        let reverse = params.is_on("reverse");
        sort(&mut top, order, reverse);
        let all = walk(self.site, top, None, |all| sort(all, order, reverse));
        let like = Like {
            name: "Content tree".into(),
            listing: Listing::Tree {
                open: params.number("startDepth").unwrap_or(1),
                search: params.is_on("searchBox"),
                all: params.is_on("expandCollapseAll"),
            },
            preview: match params.is_on("excerpt") {
                true => Preview::Excerpt,
                false => Preview::None,
            },
            space: false,
            labels: false,
        };
        Ok(Out::Pages(self.pages(like, all)?))
    }

    pub fn no_space(&self, key: &str) -> Out {
        Out::Problem(format!("There is no space {key}, or you can't see it."))
    }

    /// What a query finds, or the labels and spaces from before there were queries. Otherwise what
    /// the macro shows instead.
    pub fn found(&self) -> Result<Result<Found<'a>, Out>, StoreError> {
        let params = self.params;
        let (name, all, gaps, empty) = match params.chosen("cql") {
            Some(query) => {
                let cql = match cql::parse(query) {
                    Ok(cql) => cql,
                    Err(error) => {
                        let why = format!("This filter isn't right: {}.", error.message);
                        return Ok(Err(Out::Problem(why)));
                    }
                };
                let now = self.around.cql()?;
                let texts = self.around.texts()?;
                let ask = |only_others| {
                    let copy = Asked {
                        site: self.site,
                        store: self.around.store,
                        texts,
                        only_others,
                    };
                    cql::answer(&cql, &copy, &now)
                };
                let cql::Answer::Known(hits) = ask(false) else {
                    return Ok(Err(Out::Ask));
                };
                let files = matches!(ask(true), cql::Answer::Ask(_));
                let hits = hits.iter().filter_map(|hit| self.site.get(hit.id));
                let labels = cql.labels().join(", ");
                (labels, hits.collect(), files.then_some(NO_FILES), NO_FIT)
            }
            None => {
                let all = params.chosen("operator") == Some("AND");
                let words = params.chosen("labels").or_else(|| params.chosen("label"));
                let labels = Labels::read(words.unwrap_or_default(), all);
                if labels.is_empty() {
                    return Ok(Err(Out::Problem("Choose a label for this list.".into())));
                }
                let kinds = Kinds::read(params.chosen("type").unwrap_or_default());
                let keys = ["spaces", "space", "key"];
                let filter = Filter {
                    spaces: self.spaces(keys.iter().find_map(|it| params.chosen(it))),
                    by: params.chosen("author").map(|it| (By::Maker, it)),
                    made_since: None,
                    kinds: kinds.content,
                    labels: &labels,
                };
                let Some(mut found) = self.find(&filter) else {
                    return Ok(Err(Out::Ask));
                };
                sort(&mut found, Order::Changed, true);
                let nothing = none_in(&filter.spaces, NO_FIT);
                (
                    labels.words(),
                    found,
                    kinds.files.then_some(NO_FILES),
                    nothing,
                )
            }
        };
        Ok(Ok(Found {
            name,
            all,
            gaps,
            empty,
        }))
    }

    fn by_label(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let Found {
            name,
            all: mut found,
            gaps,
            empty: nothing,
        } = match self.found()? {
            Ok(found) => found,
            Err(out) => return Ok(out),
        };
        // Without a choice Confluence puts first what fits best, and nobody can say what that is.
        if let Some(order) = self.order() {
            sort(&mut found, order, params.is_on("reverse"));
        }
        let most = params.number("max").unwrap_or(15).min(500);
        let more = found.len() > most;
        found.truncate(most);
        let like = Like {
            name: with_label(&name),
            listing: Listing::Bullets,
            preview: self.preview(),
            space: params.is_on("showSpace"),
            labels: params.is_on("showLabels"),
        };
        let mut pages = self.pages(like, found.into_iter().map(|it| (0, it)))?;
        pages.title = params.chosen("title").map(String::from);
        pages.more = more;
        pages.gaps = pages.gaps.or(gaps);
        pages.empty = nothing;
        Ok(Out::Pages(pages))
    }

    fn report(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let labels = Labels::any_of(params.get("labels"));
        if labels.is_empty() {
            return Ok(Out::Problem("Choose a label for this list.".into()));
        }
        let filter = Filter {
            spaces: self.spaces(params.chosen("spaces")),
            by: None,
            made_since: None,
            kinds: vec![Kind::Page, Kind::Blog],
            labels: &labels,
        };
        let Some(mut found) = self.find(&filter) else {
            return Ok(Out::Ask);
        };
        let order = match params.get("sort") {
            "Page title" => Order::Title,
            "Page created" => Order::Created,
            _ => Order::Changed,
        };
        sort(&mut found, order, params.is_on("reverse"));
        let most = params.number("maxResults").unwrap_or(20);
        let more = found.len() > most;
        found.truncate(most);
        let comments = params.is_on("showCommentsCount");
        let likes = params.is_on("showLikesCount");
        let mut columns = vec!["Title", "Creator", "Modified"];
        columns.extend(comments.then_some("Comments"));
        columns.extend(likes.then_some("Likes"));
        let mut rows = Vec::new();
        for it in found {
            let mut cells = vec![
                Cell::Title(it.title.clone()),
                Cell::Person(self.person(it.made_by.as_deref())?),
                Cell::When(it.changed()),
            ];
            if comments {
                let count = self.around.store.comments(it.id)?.len();
                cells.push(Cell::Number(count as u64));
            }
            // `find` left out everything whose labels and likes aren't known.
            let count = it.extras.as_ref().map_or(0, |it| it.likes);
            cells.extend(likes.then_some(Cell::Number(count)));
            rows.push(TableRow {
                id: it.id,
                address: self.address(it),
                cells,
            });
        }
        let is_whole = self.is_whole() && (!comments || self.around.store.comments_complete()?);
        Ok(Out::Table(Table {
            name: with_label(&labels.words()),
            columns: columns.into_iter().map(String::from).collect(),
            rows,
            page: 20,
            more,
            search: self.search_of(&filter, order),
            files: None,
            gaps: (!is_whole).then_some(COPYING),
            empty: none_in(&filter.spaces, NO_LABEL),
        }))
    }

    /// The same list on the page "Search", which can't sort by title.
    fn search_of(&self, filter: &Filter, order: Order) -> Filters {
        let field = |field: &str, all: Vec<Choice>| FieldFilter {
            field: field.into(),
            test: Test::Any(all.into_iter().map(Some).collect()),
        };
        let choice = |name: &str, id: &str| Choice {
            name: name.into(),
            ids: vec![id.into()],
        };
        let labels = filter.labels.names().iter().map(|it| choice(it, it));
        let kinds = ["page", find::LIVE, "blogpost"];
        let kinds = find::KINDS.iter().filter(|it| kinds.contains(&it.0));
        let kinds = kinds.map(|(id, name)| choice(name, id));
        let mut fields = vec![
            field(find::LABEL, labels.collect()),
            field(find::KIND, kinds.collect()),
        ];
        let is_in = |it: &&Space| filter.spaces.contains(&it.id);
        let spaces: Vec<&Space> = self.site.spaces.iter().filter(is_in).collect();
        if spaces.len() < self.site.spaces.len() {
            let spaces = spaces.iter().map(|it| choice(&it.name, &it.key));
            fields.push(field(find::SPACE, spaces.collect()));
        }
        Filters {
            archived: spaces.iter().any(|it| it.archived),
            fields,
            sort: match order {
                Order::Created => Sort::Created,
                _ => Sort::Changed,
            },
            ..Filters::default()
        }
    }

    fn posts(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let labels = Labels::read(params.get("labels"), false);
        let since = match self.since("time") {
            Ok(since) => since,
            Err(problem) => return Ok(Out::Problem(problem)),
        };
        let filter = Filter {
            spaces: self.spaces(Some(params.get("spaces"))),
            by: params.chosen("author").map(|it| (By::Maker, it)),
            made_since: since,
            kinds: vec![Kind::Blog],
            labels: &labels,
        };
        let Some(mut found) = self.find(&filter) else {
            return Ok(Out::Ask);
        };
        match self.order() {
            Some(order) => sort(&mut found, order, params.is_on("reverse")),
            // Without a choice it can't be reversed either.
            None => sort(&mut found, Order::Created, true),
        }
        let most = params.number("max").unwrap_or(15);
        let more = found.len() > most;
        found.truncate(most);
        let titles = params.get("content") == "titles";
        let like = Like {
            name: "Blog posts".into(),
            listing: match titles {
                true => Listing::Bullets,
                false => Listing::Posts,
            },
            preview: match params.get("content") {
                "titles" => Preview::None,
                "excerpts" => Preview::Top,
                _ => Preview::Whole,
            },
            space: titles,
            labels: !titles,
        };
        let mut pages = self.pages(like, found.iter().map(|it| (0, *it)))?;
        for (row, it) in pages.rows.iter_mut().zip(found) {
            row.by = self.person(it.made_by.as_deref())?;
            row.at = it.made;
            row.happened = Some(Happened::Created);
        }
        pages.more = more;
        pages.empty = none_in(&filter.spaces, "There are no blog posts.");
        Ok(Out::Pages(pages))
    }

    fn since(&self, name: &str) -> Result<Option<DateTime<Utc>>, String> {
        let Some(text) = self.params.chosen(name) else {
            return Ok(None);
        };
        let at = since(text, self.around.now.at);
        let why = || format!("“{text}” isn't a time. Use one such as 3d or 2h 30m.");
        at.map(Some).ok_or_else(why)
    }

    fn recent(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let listing = match params.get("theme") {
            "social" => Listing::ByPerson,
            "sidebar" => Listing::Narrow,
            _ => Listing::Updates,
        };
        let labels = Labels::read(params.get("labels"), false);
        let updates = Updates {
            spaces: self.spaces(Some(params.get("spaces"))),
            kinds: Kinds::read(params.get("types")),
            by: params.chosen("author"),
            also_made: false,
            labels: &labels,
            most: params.number("max").unwrap_or(15).min(200),
        };
        let Some(mut pages) = self.updates(&updates, "Recent updates".into(), listing)? else {
            return Ok(Out::Ask);
        };
        pages.title = (!params.is_on("hideHeading")).then(|| "Recent updates".into());
        Ok(Out::Pages(pages))
    }

    fn dashboard(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let labels = Labels::any_of(params.get("labels"));
        let none = Labels::default();
        let mut updates = Updates {
            spaces: self.spaces(Some(params.get("spaces"))),
            kinds: Kinds::read(params.get("types")),
            by: params.chosen("users"),
            also_made: false,
            labels: &labels,
            // Nobody can choose this, and Confluence doesn't show it outside a browser.
            most: 20,
        };
        let name = || "Recently updated".to_string();
        let mut found = self.updates(&updates, name(), Listing::Updates)?;
        // The help says that labels which nothing has don't count.
        if !labels.is_empty() && found.as_ref().is_some_and(|it| it.rows.is_empty()) {
            updates.labels = &none;
            found = self.updates(&updates, name(), Listing::Updates)?;
            // A file can still have one.
            if let Some(pages) = found.as_mut().filter(|_| updates.kinds.files) {
                pages.gaps = pages.gaps.or(Some(FILES_WITH_LABELS));
            }
        }
        Ok(found.map_or(Out::Ask, Out::Pages))
    }

    fn by_user(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let Some(by) = params.chosen("author") else {
            return Ok(Out::Problem("Choose a person for this list.".into()));
        };
        let updates = Updates {
            spaces: self.spaces(Some(params.get("spaces"))),
            kinds: Kinds::read(""),
            by: Some(by),
            also_made: true,
            labels: &Labels::default(),
            most: params.number("max").unwrap_or(15).min(500),
        };
        let name = self.around.store.person(by)?;
        let name = format!("Content by {}", name.as_deref().unwrap_or("someone"));
        let pages = self.updates(&updates, name, Listing::Updates)?;
        Ok(pages.map_or(Out::Ask, Out::Pages))
    }

    /// What was changed last, with comments and files. `None` when only Confluence can say it.
    fn updates(
        &self,
        updates: &Updates,
        name: String,
        listing: Listing,
    ) -> Result<Option<Pages>, StoreError> {
        let by: Option<Vec<String>> = updates.by.map(|by| parts(by).map(String::from).collect());
        let filter = Filter {
            spaces: updates.spaces.clone(),
            by: updates.by.map(|by| match updates.also_made {
                true => (By::Either, by),
                false => (By::Changer, by),
            }),
            made_since: None,
            kinds: updates.kinds.content.clone(),
            labels: updates.labels,
        };
        let Some(mut found) = self.find(&filter) else {
            return Ok(None);
        };
        // One more than fits tells whether there is more.
        let most = updates.most + 1;
        found.sort_by_key(|it| Reverse(it.changed()));
        found.truncate(most);
        let mut rows = Vec::new();
        for it in found {
            let made = it.version.is_none_or(|it| it.number <= 1);
            rows.push(Row {
                by: self.person(it.changed_by.as_deref())?,
                at: it.changed(),
                happened: Some(match made {
                    true => Happened::Created,
                    false => Happened::Updated,
                }),
                ..self.row(it)
            });
        }
        // A comment can't have a label. A file can, but the copy doesn't have those.
        let has_others = updates.labels.is_empty();
        if updates.kinds.comments && has_others {
            let store = self.around.store;
            for last in store.last_comments(&updates.spaces, by.as_deref(), most)? {
                let Some(it) = self.site.get(last.page) else {
                    continue;
                };
                rows.push(Row {
                    entry: Entry::Comment,
                    by: self.person(last.by.as_deref())?,
                    at: Some(last.at),
                    happened: Some(Happened::Commented),
                    ..self.row(it)
                });
            }
        }
        let has_files = updates.kinds.files && has_others;
        if has_files && by.is_none() {
            for file in self.around.store.last_files(&updates.spaces, most)? {
                let Some(it) = self.site.get(file.page) else {
                    continue;
                };
                rows.push(Row {
                    title: file.name,
                    entry: Entry::File(file.id),
                    at: Some(file.version.at),
                    happened: Some(Happened::Attached),
                    ..self.row(it)
                });
            }
        }
        rows.sort_by_key(|it| Reverse(it.at));
        let more = rows.len() > updates.most;
        rows.truncate(updates.most);
        let files = match (updates.kinds.files, has_others, by.is_some()) {
            (true, false, _) => Some(NO_FILES),
            (true, true, true) => Some(FILES_OF),
            _ => None,
        };
        let store = self.around.store;
        let is_whole = self.is_whole()
            && (!updates.kinds.comments || !has_others || store.comments_complete()?)
            && (!has_files || store.files_complete()?);
        Ok(Some(Pages {
            title: None,
            name,
            listing,
            rows,
            more,
            gaps: (!is_whole).then_some(COPYING).or(files),
            empty: none_in(&updates.spaces, "There are no recent updates."),
        }))
    }

    fn starred(&self) -> Result<Out, StoreError> {
        let is_starred = |it: &&Content| it.extras.as_ref().is_some_and(|it| it.starred);
        let mut found: Vec<&Content> = self.site.all.iter().filter(is_starred).collect();
        // Confluence puts the last starred first, but nobody tells when that was.
        sort(&mut found, Order::Changed, true);
        let like = Like {
            name: "Starred content".into(),
            listing: Listing::Bullets,
            preview: Preview::None,
            space: true,
            labels: false,
        };
        let mut pages = self.pages(like, found.into_iter().map(|it| (0, it)))?;
        if !self.around.store.extras_complete()? {
            pages.gaps = Some(COPYING);
        }
        pages.empty = "You haven't starred anything.";
        Ok(Out::Pages(pages))
    }

    fn index(&self) -> Result<Out, StoreError> {
        let is_here = |it: &&Content| it.kind == Kind::Page && Some(it.space) == self.here;
        let mut found: Vec<&Content> = self.site.all.iter().filter(is_here).collect();
        sort(&mut found, Order::Title, false);
        // With signs last, as the letters are.
        found.sort_by_key(|it| letter(&it.title) == SIGNS);
        let like = Like {
            name: "Page index".into(),
            listing: Listing::Letters,
            preview: Preview::Start,
            space: false,
            labels: false,
        };
        let mut pages = self.pages(like, found.into_iter().map(|it| (0, it)))?;
        for row in &mut pages.rows {
            row.group = Some(letter(&row.title));
        }
        pages.title = Some("Space index".into());
        pages.empty = "There are no pages in this space.";
        Ok(Out::Pages(pages))
    }

    fn map(&self) -> Result<Out, StoreError> {
        let params = self.params;
        // One label. Confluence finds nothing for two with a comma.
        let label = params.get("");
        if label.is_empty() {
            return Ok(Out::Problem("Choose a label for this map.".into()));
        }
        let labels = Labels::any_of(label);
        let filter = Filter {
            spaces: self.spaces(None),
            by: None,
            made_since: None,
            kinds: vec![Kind::Page, Kind::Blog],
            labels: &labels,
        };
        let Some(mut found) = self.find(&filter) else {
            return Ok(Out::Ask);
        };
        if label.contains(',') {
            found.clear();
        }
        sort(&mut found, Order::Title, false);
        let pixels = |name, default: u32| {
            let digits = params.get(name).trim_end_matches("px").trim();
            digits.parse().unwrap_or(default).clamp(20, 1000)
        };
        let like = Like {
            name: with_label(label),
            listing: Listing::Grid {
                columns: params.number("wrapAfter").unwrap_or(5),
                width: pixels("cellWidth", 90),
                height: pixels("cellHeight", 60),
            },
            preview: Preview::None,
            space: false,
            labels: false,
        };
        let mut pages = self.pages(like, found.into_iter().map(|it| (0, it)))?;
        pages.title = params.chosen("title").map(String::from);
        pages.empty = "There is nothing with this label.";
        Ok(Out::Pages(pages))
    }

    fn search(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let query = params.get("query");
        let kinds = match params.chosen("type") {
            None => Kind::ALL.to_vec(),
            Some("page") => vec![Kind::Page],
            Some("blogpost") => vec![Kind::Blog],
            // The copy can't search in these.
            Some(_) => return Ok(Out::Ask),
        };
        let is_operator = |word: &str| {
            matches!(word, "AND" | "OR" | "NOT")
                || word.starts_with(['+', '-', '!'])
                || word.contains(['(', ')', '[', ']', '{', '}', '*', '?', '~', '^', ':'])
                || word.contains("&&")
                || word.contains("||")
        };
        if query.split_whitespace().any(is_operator) || params.chosen("contributor").is_some() {
            return Ok(Out::Ask);
        }
        let since = match self.since("lastModified") {
            Ok(since) => since,
            Err(problem) => return Ok(Out::Problem(problem)),
        };
        if query.is_empty() {
            return Ok(Out::Problem("This search has no words.".into()));
        }
        let spaces = self.spaces(params.chosen("spacekey"));
        let hits = self.around.store.any_word(query)?;
        let mut found: Vec<&Content> = hits
            .iter()
            .filter_map(|hit| self.site.get(hit.id))
            .filter(|it| spaces.contains(&it.space) && kinds.contains(&it.kind))
            .filter(|it| since.is_none_or(|since| it.changed().is_some_and(|at| at >= since)))
            .collect();
        let most = params.number("maxLimit").unwrap_or(10);
        let more = found.len() > most;
        found.truncate(most);
        let like = Like {
            name: format!("Search results for {query}"),
            listing: Listing::Bullets,
            preview: Preview::None,
            space: true,
            labels: false,
        };
        let mut pages = self.pages(like, found.iter().map(|it| (0, *it)))?;
        for (row, it) in pages.rows.iter_mut().zip(found) {
            row.at = it.changed();
        }
        pages.more = more;
        let all_texts = self.around.store.texts_complete()?;
        pages.gaps = pages.gaps.or(match (all_texts, params.chosen("type")) {
            (false, _) => Some(COPYING),
            (true, None) => Some(NOT_SEARCHED),
            (true, Some(_)) => None,
        });
        pages.empty = none_in(&spaces, "Nothing has these words.");
        Ok(Out::Pages(pages))
    }

    fn search_box(&self) -> Result<Out, StoreError> {
        let params = self.params;
        let space = match params.chosen("spaceKey") {
            Some(key) => {
                let found = spaces(key, &self.site.spaces, self.here);
                match (found.len(), found.iter().next()) {
                    (1, Some(id)) => self.site.space(*id).map(|it| (*id, it.name.clone())),
                    (0, _) => return Ok(self.no_space(key)),
                    // Such as `@all`.
                    _ => None,
                }
            }
            None => None,
        };
        let kind = params.get("type");
        Ok(Out::Search(SearchBox {
            placeholder: params.get("placeholder").into(),
            large: params.get("size") == "large",
            space,
            under: None,
            labels: parts(params.get("labels")).map(String::from).collect(),
            kind: (kind != "all").then(|| kind.into()),
            shows: match params.get("additional") {
                "none" => Shows::Nothing,
                "page excerpt" => Shows::Excerpt,
                _ => Shows::Space,
            },
        }))
    }

    fn search_below(&self) -> Result<Out, StoreError> {
        let root = match self.params.chosen("rootPage") {
            Some(title) => match page(title, self.site, self.here) {
                Some(it) => Some(it),
                None => return Ok(self.no_page(title)),
            },
            None => self.around.here()?,
        };
        Ok(Out::Search(SearchBox {
            placeholder: "Search".into(),
            large: false,
            space: None,
            under: root.map(|it| (it.id, it.title.clone())),
            labels: Vec::new(),
            kind: None,
            shows: Shows::Nothing,
        }))
    }

    /// Whether the copy has all content that this macro is about.
    pub fn is_whole(&self) -> bool {
        let by_star = ["spaces", "space", "key", "spacekey"]
            .iter()
            .any(|it| self.params.get(it).contains("@fav"));
        self.site.is_whole && !(by_star && self.site.spaces.iter().any(|it| it.starred.is_none()))
    }

    /// All of them when nobody chose.
    pub fn spaces(&self, chosen: Option<&str>) -> HashSet<u64> {
        spaces(chosen.unwrap_or("@all"), &self.site.spaces, self.here)
    }

    /// In no order. `None` when only Confluence can say it, because the copy doesn't have the labels
    /// of something that could be in it.
    fn find(&self, filter: &Filter) -> Option<Vec<&'a Content>> {
        if filter.labels.strange {
            return None;
        }
        let mut found = Vec::new();
        for it in &self.site.all {
            let by = |id: &Option<String>, who: &str| {
                id.as_ref().is_some_and(|id| parts(who).any(|it| it == id))
            };
            let fits = filter.spaces.contains(&it.space)
                && filter.kinds.contains(&it.kind)
                && filter
                    .made_since
                    .is_none_or(|since| it.made.is_some_and(|at| at >= since))
                && match filter.by {
                    Some((By::Maker, who)) => by(&it.made_by, who),
                    Some((By::Changer, who)) => by(&it.changed_by, who),
                    Some((By::Either, who)) => by(&it.made_by, who) || by(&it.changed_by, who),
                    None => true,
                };
            if fits && filter.labels.fit(it)? {
                found.push(it);
            }
        }
        Some(found)
    }
}

struct Updates<'a> {
    spaces: HashSet<u64>,
    kinds: Kinds,
    /// Account ids.
    by: Option<&'a str>,
    /// Also what this person made and someone else changed later.
    also_made: bool,
    labels: &'a Labels,
    most: usize,
}

struct Filter<'a> {
    spaces: HashSet<u64>,
    by: Option<(By, &'a str)>,
    made_since: Option<DateTime<Utc>>,
    kinds: Vec<Kind>,
    labels: &'a Labels,
}

#[derive(Clone, Copy)]
enum By {
    Maker,
    Changer,
    Either,
}

const NO_FIT: &str = "Nothing fits this filter.";
const NO_LABEL: &str = "There is nothing with these labels.";

/// What to say for an empty list.
fn none_in(spaces: &HashSet<u64>, nothing: &'static str) -> &'static str {
    match spaces.is_empty() {
        true => "No space fits this list. It can be gone, or you may not see it.",
        false => nothing,
    }
}

fn with_label(labels: &str) -> String {
    match (labels.is_empty(), labels.contains(',')) {
        (true, _) => "Filtered content".into(),
        (false, false) => format!("Content with the label {labels}"),
        (false, true) => format!("Content with the labels {labels}"),
    }
}

const SIGNS: &str = "!@#$";

/// Under which letter a title goes. Confluence leaves out titles that start with an accent or a
/// sign. Here they go where someone would look.
fn letter(title: &str) -> &'static str {
    const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    match fold(title.trim()).chars().next() {
        Some('0'..='9') => "0-9",
        Some(c @ 'a'..='z') => {
            let at = c as usize - 'a' as usize;
            &LETTERS[at..=at]
        }
        _ => SIGNS,
    }
}
