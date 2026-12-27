//! Answers [`Cql`] from the local copy. Each part of a query says yes, no or maybe about a page,
//! so what the copy doesn't know only matters when the rest of the query doesn't decide.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use chrono::{DateTime, Days, Months, NaiveDate, TimeDelta, Utc, Weekday};
use chrono_tz::Tz;

use super::{
    Cql, Join, Words,
    fields::{DATE_FUNCTIONS, Field},
    words,
    words::{Seen, Sure, cut},
};
use crate::{
    jql::{
        Clause, Op, Order, Value,
        dates::{Clock, increment},
    },
    search::fold,
    wiki::{Content, Kind, Space},
};

/// Everything that CQL finds, except people.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum What {
    #[default]
    Page,
    Blog,
    Folder,
    Whiteboard,
    Database,
    /// A smart link in the content tree.
    Link,
    Slides,
    Comment,
    File,
    Space,
}

impl What {
    pub const ALL: [What; 10] = [
        What::Page,
        What::Blog,
        What::Folder,
        What::Whiteboard,
        What::Database,
        What::Link,
        What::Slides,
        What::Comment,
        What::File,
        What::Space,
    ];

    pub(in crate::wiki) fn of(kind: Kind) -> What {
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

    /// How CQL calls it.
    pub fn name(self) -> &'static str {
        match self {
            What::Page => "page",
            What::Blog => "blogpost",
            What::Folder => "folder",
            What::Whiteboard => "whiteboard",
            What::Database => "database",
            What::Link => "embed",
            What::Slides => "slide",
            What::Comment => "comment",
            What::File => "attachment",
            What::Space => "space",
        }
    }
}

/// Something that CQL can find. `None` is for what the copy doesn't know, never for "nothing".
#[derive(Clone, Default)]
pub struct Page<'a> {
    /// For a file the number in `att123`.
    pub id: u64,
    pub what: What,
    pub space: u64,
    /// `Some(None)` is for the top of a space.
    pub parent: Option<Option<u64>>,
    pub title: &'a str,
    pub live: bool,
    pub made: Option<DateTime<Utc>>,
    pub made_by: Option<&'a str>,
    pub changed: Option<DateTime<Utc>>,
    pub changed_by: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub labels: Option<&'a [String]>,
    /// By this person, and so is `watched`.
    pub starred: Option<bool>,
    pub watched: Option<bool>,
    /// The people in its text.
    pub mentions: Option<&'a [String]>,
    /// [`Pages::text`] has its text.
    pub has_text: bool,
}

impl<'a> Page<'a> {
    /// From the copy. `has_text` is about a page or blog post, because the others have none.
    pub(in crate::wiki) fn of(it: &'a Content, has_text: bool) -> Page<'a> {
        Page {
            id: it.id,
            what: What::of(it.kind),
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
            has_text: has_text || !matches!(it.kind, Kind::Page | Kind::Blog),
        }
    }

    fn hit(&self) -> Hit {
        Hit {
            what: self.what,
            id: self.id,
        }
    }
}

/// A space.
#[derive(Clone, Default)]
pub struct Area<'a> {
    pub id: u64,
    pub key: &'a str,
    pub title: &'a str,
    /// As Confluence calls it, such as `global`, `personal` or `collaboration`.
    pub kind: &'a str,
    pub categories: Option<&'a [String]>,
    pub starred: Option<bool>,
}

impl<'a> Area<'a> {
    /// From the copy.
    pub(in crate::wiki) fn of(it: &'a Space) -> Area<'a> {
        Area {
            id: it.id,
            key: &it.key,
            title: &it.name,
            // The copy doesn't have the others, and an unknown one makes the query ask Confluence.
            kind: if it.personal { "personal" } else { "" },
            categories: it.categories.as_deref(),
            starred: it.starred,
        }
    }
}

/// What a query needs from the local copy.
pub trait Pages {
    /// Everything of the kinds that it [`has`](Self::has). Confluence never finds what is a draft,
    /// archived, in the trash or in an archived space, so leave those out.
    fn pages(&self) -> Vec<Page<'_>>;

    /// All spaces that aren't archived.
    fn spaces(&self) -> Vec<Area<'_>>;

    /// Whether `pages` has all of this kind. If not, a query that could find one goes to
    /// Confluence.
    fn has(&self, what: What) -> bool;

    /// The plain text, without the title and the labels.
    fn text(&self, page: Hit) -> Option<String>;

    /// Makes a search in texts fast: every page with a word in its title, labels or text that
    /// starts with these letters and digits. They have no capitals or accents. More pages than
    /// that is fine, and fewer isn't. `None` when it can't tell.
    fn starting(&self, _letters: &str) -> Option<HashSet<Hit>> {
        None
    }
}

/// Who asks, when and where.
pub struct Now {
    pub at: DateTime<Utc>,
    /// Of the account.
    pub zone: Tz,
    /// The account id.
    pub me: String,
    /// As Confluence has it, which isn't what Jira has: on the test site Monday and Sunday.
    pub week_start: Option<Weekday>,
    /// For `currentSpace()`: the space of the page that the query is on.
    pub space: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hit {
    pub what: What,
    pub id: u64,
}

/// In the order of the query, or what changed last first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Known(Vec<Hit>),
    /// Confluence has to say. These are in its answer for certain, so they can show first.
    Ask(Vec<Hit>),
}

pub fn answer(cql: &Cql, pages: &dyn Pages, now: &Now) -> Answer {
    let all = pages.pages();
    let binder = Binder {
        pages,
        spaces: pages.spaces(),
        clock: Clock {
            now: now.at,
            zone: now.zone,
            week_start: now.week_start,
        },
        now,
    };
    let mut ask = false;
    let test = binder.clause(&cql.clause, &mut ask);
    let look = Look {
        pages,
        clock: &binder.clock,
        // Spaces and files have numbers of their own.
        parents: all
            .iter()
            .filter(|page| !matches!(page.what, What::Space | What::File | What::Comment))
            .map(|page| (page.id, page.parent))
            .collect(),
    };
    let mut elsewhere = What::ALL.into_iter().filter(|what| !pages.has(*what));
    ask |= elsewhere.any(|what| look.at(&test, what, None) != Sure::No);

    let mut found = Vec::new();
    for page in &all {
        match look.at(&test, page.what, Some(page)) {
            Sure::Yes => found.push(page),
            Sure::Maybe => ask = true,
            Sure::No => {}
        }
    }
    ask |= !sort(&mut found, &cql.order);
    let found = found.iter().map(|page| page.hit()).collect();
    if ask {
        Answer::Ask(found)
    } else {
        Answer::Known(found)
    }
}

/// `false` when only Confluence knows this order.
fn sort(found: &mut [&Page], order: &[Order]) -> bool {
    let mut known = true;
    found.sort_by_key(|page| Reverse(page.changed));
    // Confluence sorts times by whole seconds. Each sort keeps the order of the one before, so the most important comes last.
    for Order { field, descending } in order.iter().rev() {
        let field = Field::named(field).filter(|field| field.sorts());
        let down = *descending == Some(true);
        match field {
            Some(Field::Title) => by(found, down, |page| Some(fold(page.title))),
            // Confluence sorts these as texts, with folders, databases and smart links behind
            // the rest. A file goes by its number. Slides and spaces weren't there to look at.
            Some(Field::Id) => {
                known &= !found
                    .iter()
                    .any(|page| matches!(page.what, What::Slides | What::Space));
                by(found, down, |page| {
                    let behind = matches!(page.what, What::Folder | What::Link | What::Database);
                    (behind, page.id.to_string())
                });
            }
            Some(Field::Created) => {
                known &= found.iter().all(|page| page.made.is_some());
                by(found, down, |page| page.made.map(|at| at.timestamp()));
            }
            Some(_) => {
                known &= found.iter().all(|page| page.changed.is_some());
                by(found, down, |page| page.changed.map(|at| at.timestamp()));
            }
            None => known = false,
        }
    }
    known
}

fn by<K: Ord>(found: &mut [&Page], down: bool, key: impl Fn(&Page) -> K) {
    match down {
        true => found.sort_by_cached_key(|page| Reverse(key(page))),
        false => found.sort_by_cached_key(|page| key(page)),
    }
}

/// A part of a query, with everything looked up that isn't about one page.
enum Test {
    All(Vec<Test>),
    Any(Vec<Test>),
    Not(Box<Test>),
    /// Only Confluence knows.
    Strange,
    What(Vec<What>),
    Live,
    Id(Vec<Hit>),
    Parent(Vec<u64>),
    Ancestor(Vec<u64>),
    Date(Field, Op, When),
    Person(Field, Vec<String>),
    Label(Vec<String>),
    /// By the id of a space.
    Space(HashMap<u64, Sure>),
    Title(Vec<String>),
    TitleHas(Words),
    TextHas(Words, Option<HashSet<Hit>>),
}

#[derive(Clone, Copy)]
enum When {
    Day(NaiveDate),
    Minute(i64),
}

fn minute(at: DateTime<Utc>) -> i64 {
    at.timestamp().div_euclid(60)
}

struct Binder<'a> {
    pages: &'a dyn Pages,
    spaces: Vec<Area<'a>>,
    clock: Clock,
    now: &'a Now,
}

impl Binder<'_> {
    fn clause(&self, clause: &Clause, ask: &mut bool) -> Test {
        let mut all = |parts: &[Clause]| {
            let mut parts: Vec<_> = parts.iter().map(|part| self.clause(part, ask)).collect();
            // Texts take the longest, and the others often decide.
            parts.sort_by_key(Test::reads_text);
            parts
        };
        match clause {
            Clause::And(parts) => Test::All(all(parts)),
            Clause::Or(parts) => Test::Any(all(parts)),
            Clause::Not(part) => Test::Not(Box::new(self.clause(part, ask))),
            Clause::Term { field, op, value } => {
                let test = Field::named(field).and_then(|field| self.term(field, *op, value));
                match test {
                    Some(test) if matches!(op, Op::NotEqual | Op::NotIn | Op::NotLike) => {
                        Test::Not(Box::new(test))
                    }
                    Some(test) => test,
                    None => {
                        *ask = true;
                        Test::Strange
                    }
                }
            }
            Clause::History { .. } => {
                *ask = true;
                Test::Strange
            }
        }
    }

    /// Without the "not" of the operator. `None` when only Confluence can say it.
    fn term(&self, field: Field, op: Op, value: &Value) -> Option<Test> {
        if field.is_date() {
            return Some(Test::Date(field, op, self.when(value)?));
        }
        if matches!(
            field,
            Field::Space | Field::SpaceType | Field::SpaceCategory
        ) {
            return self.space(field, op, value);
        }
        if field.is_person() {
            let people = flat(value).into_iter().map(|value| match value {
                Value::Function { name, args } if name == "currentUser" && args.is_empty() => {
                    Some(self.now.me.clone())
                }
                value => plain(value).map(String::from),
            });
            let people: Option<Vec<_>> = people.collect();
            // The copy only has what this person starred and watches.
            let mine = matches!(field, Field::Favourite | Field::Watcher);
            let people = people.filter(|all| !mine || all.iter().all(|it| *it == self.now.me))?;
            return Some(Test::Person(field, people));
        }
        let texts: Option<Vec<&str>> = flat(value).into_iter().map(plain).collect();
        let texts = texts?;
        let ids = || -> Option<Vec<u64>> { texts.iter().map(|text| text.parse().ok()).collect() };
        Some(match field {
            Field::Ancestor => Test::Ancestor(ids()?),
            Field::Parent => Test::Parent(ids()?),
            Field::Id => {
                let contents = What::ALL.into_iter();
                let contents = contents.filter(|it| !matches!(it, What::Space | What::File));
                let hits = texts
                    .iter()
                    .flat_map(|text| match text.strip_prefix("att") {
                        Some(file) => vec![(What::File, file)],
                        // `id = 123` finds neither `att123` nor a space.
                        None => contents.clone().map(|what| (what, *text)).collect(),
                    });
                let hits = hits.map(|(what, id)| {
                    let id = id.parse().ok()?;
                    Some(Hit { what, id })
                });
                Test::Id(hits.collect::<Option<_>>()?)
            }
            Field::Label => {
                let label = |text: &&str| {
                    let label = text.to_lowercase();
                    let label = label.strip_prefix("global:").unwrap_or(&label).to_string();
                    (!label.contains(':')).then_some(label)
                };
                Test::Label(texts.iter().map(label).collect::<Option<_>>()?)
            }
            Field::Type => {
                let what = |text: &&str| What::ALL.into_iter().find(|what| what.name() == *text);
                Test::What(texts.iter().map(what).collect::<Option<_>>()?)
            }
            Field::Subtype => texts.iter().all(|it| *it == "live").then_some(Test::Live)?,
            Field::Title if op != Op::Like && op != Op::NotLike => {
                let odd = |text: &&str| text.contains(['"', '\\']);
                if texts.iter().any(odd) {
                    return None;
                }
                Test::Title(texts.iter().map(|text| fold(text)).collect())
            }
            Field::Title => Test::TitleHas(words(texts[0], Join::All).ok()?),
            Field::Text => {
                let words = words(texts[0], Join::All).ok()?;
                let narrowed = words.narrow(&|letters| self.pages.starting(letters));
                Test::TextHas(words, narrowed)
            }
            // Confluence ranks these, and leaves out as it likes.
            Field::SiteSearch => return None,
            Field::SpaceTitle => {
                let words = words(texts[0], Join::All).ok()?;
                let found = |area: &Area| {
                    words.find(&Seen {
                        parts: vec![cut(area.title)],
                        whole: true,
                    })
                };
                self.spaces_where(found)
            }
            _ => return None,
        })
    }

    fn spaces_where(&self, found: impl Fn(&Area) -> Sure) -> Test {
        Test::Space(self.spaces.iter().map(|it| (it.id, found(it))).collect())
    }

    fn space(&self, field: Field, op: Op, value: &Value) -> Option<Test> {
        // What a value says about a space. `None` when only Confluence can say it.
        let says = |value: &Value, area: &Area| -> Option<Sure> {
            if let Value::Function { name, args } = value {
                let is_list = matches!(op, Op::In | Op::NotIn);
                return match &**name {
                    _ if field != Field::Space || !args.is_empty() => None,
                    "favouriteSpaces" if is_list => Some(known(area.starred)),
                    "currentSpace" => Some((area.id == self.now.space?).into()),
                    _ => None,
                };
            }
            let text = plain(value)?;
            let is = |it: &str| it.eq_ignore_ascii_case(text);
            match field {
                Field::Space => Some(is(area.key).into()),
                Field::SpaceCategory => Some(known(
                    area.categories.map(|all| all.iter().any(|it| is(it))),
                )),
                _ => {
                    // How CQL sees the other kinds isn't known.
                    let known = |kind| matches!(kind, "global" | "personal");
                    let sure = match area.kind {
                        kind if known(kind) => (kind == text).into(),
                        _ => Sure::Maybe,
                    };
                    known(text).then_some(sure)
                }
            }
        };
        let values = flat(value);
        // Also without any space it has to be clear who answers.
        let ours = |value: &&Value| says(value, &Area::default()).is_some();
        values.iter().all(ours).then(|| {
            self.spaces_where(|area| {
                let best = values.iter().filter_map(|value| says(value, area)).max();
                best.unwrap_or(Sure::No)
            })
        })
    }

    fn when(&self, value: &Value) -> Option<When> {
        let at = match value {
            Value::Word(text) | Value::Quoted(text) => {
                let moment = self.clock.written(text)?;
                if !moment.timed {
                    return Some(When::Day(self.clock.day(moment.at)));
                }
                moment.at
            }
            Value::Function { name, args } if name == "now" => match args.first() {
                None => self.clock.now,
                Some(arg) => self.now_and(unit_of(arg)?)?,
            },
            Value::Function { name, args } if DATE_FUNCTIONS.contains(&name.as_str()) => {
                let arg = args.first().map(|arg| arg.trim().to_string());
                if let Some(arg) = &arg {
                    unit_of(arg)?;
                }
                self.clock.function(name, arg.as_slice())?
            }
            _ => return None,
        };
        Some(When::Minute(minute(at)))
    }

    /// Such as `now("-4w")`.
    fn now_and(&self, (count, unit): (i32, char)) -> Option<DateTime<Utc>> {
        let now = self.clock.now;
        let (size, back) = (count.unsigned_abs(), count < 0);
        let local = now.with_timezone(&self.clock.zone).naive_local();
        let days = |each: u64| {
            let days = Days::new(u64::from(size) * each);
            match back {
                true => local.checked_sub_days(days),
                false => local.checked_add_days(days),
            }
        };
        let months = |each: u32| {
            let months = Months::new(size.checked_mul(each)?);
            match back {
                true => local.checked_sub_months(months),
                false => local.checked_add_months(months),
            }
        };
        match unit {
            'h' => now.checked_add_signed(TimeDelta::try_hours(count.into())?),
            'm' => now.checked_add_signed(TimeDelta::try_minutes(count.into())?),
            'd' => self.clock.utc(days(1)?),
            'w' => self.clock.utc(days(7)?),
            'M' => self.clock.utc(months(1)?),
            _ => self.clock.utc(months(12)?),
        }
    }
}

/// Such as `-4w`. Confluence refuses a number without a unit.
fn unit_of(arg: &str) -> Option<(i32, char)> {
    let arg = arg.trim();
    let has_unit = arg.ends_with(|c: char| c.is_ascii_alphabetic());
    has_unit.then(|| increment(arg, 'd'))?
}

fn known(sure: Option<bool>) -> Sure {
    sure.map_or(Sure::Maybe, Sure::from)
}

fn flat(value: &Value) -> Vec<&Value> {
    match value {
        Value::List(all) => all.iter().collect(),
        value => vec![value],
    }
}

/// An empty text finds everything in Confluence, whatever the field, so that is for Confluence.
fn plain(value: &Value) -> Option<&str> {
    match value {
        Value::Word(text) | Value::Quoted(text) if !text.trim().is_empty() => Some(text),
        _ => None,
    }
}

impl Test {
    fn reads_text(&self) -> bool {
        match self {
            Test::All(parts) | Test::Any(parts) => parts.iter().any(Test::reads_text),
            Test::Not(part) => part.reads_text(),
            Test::TextHas(..) => true,
            _ => false,
        }
    }
}

struct Look<'a> {
    pages: &'a dyn Pages,
    clock: &'a Clock,
    parents: HashMap<u64, Option<Option<u64>>>,
}

impl Look<'_> {
    /// Without a page: whether something of this kind could be in the answer.
    fn at(&self, test: &Test, what: What, page: Option<&Page>) -> Sure {
        let around = matches!(what, What::Comment | What::File);
        match test {
            Test::All(parts) => {
                let mut least = Sure::Yes;
                for part in parts {
                    least = least.min(self.at(part, what, page));
                    if least == Sure::No {
                        break;
                    }
                }
                return least;
            }
            Test::Any(parts) => {
                let mut most = Sure::No;
                for part in parts {
                    most = most.max(self.at(part, what, page));
                    if most == Sure::Yes {
                        break;
                    }
                }
                return most;
            }
            Test::Not(part) => return self.at(part, what, page).not(),
            Test::Strange => return Sure::Maybe,
            Test::What(all) => return all.contains(&what).into(),
            Test::Live if what != What::Page => return Sure::No,
            // Confluence never finds comments by these, nor files by the first two.
            Test::Parent(_) | Test::Ancestor(_) if around => return Sure::No,
            Test::Label(_) | Test::Title(_) | Test::TitleHas(_) if what == What::Comment => {
                return Sure::No;
            }
            _ => {}
        }
        let Some(page) = page else {
            return match test {
                Test::Id(hits) if !hits.iter().any(|hit| hit.what == what) => Sure::No,
                _ => Sure::Maybe,
            };
        };
        match test {
            Test::Live => page.live.into(),
            Test::Id(hits) => hits.contains(&page.hit()).into(),
            Test::Parent(ids) => known(
                page.parent
                    .map(|parent| parent.is_some_and(|it| ids.contains(&it))),
            ),
            Test::Ancestor(ids) => self.below(page, ids),
            Test::Date(field, op, when) => {
                let at = match field {
                    Field::Created => page.made,
                    _ => page.changed,
                };
                known(at.map(|at| {
                    let order = match when {
                        When::Day(day) => self.clock.day(at).cmp(day),
                        When::Minute(than) => minute(at).cmp(than),
                    };
                    match op {
                        Op::Less => order.is_lt(),
                        Op::More => order.is_gt(),
                        Op::AtMost => order.is_le(),
                        Op::AtLeast => order.is_ge(),
                        // `!=` is turned around outside of this.
                        _ => order.is_eq(),
                    }
                }))
            }
            Test::Person(field, people) => {
                let is = |id: Option<&str>| id.map(|id| people.iter().any(|it| it == id));
                match field {
                    Field::Creator => known(is(page.made_by)),
                    Field::Owner => known(is(page.owner)),
                    Field::Favourite => known(page.starred),
                    Field::Watcher => known(page.watched),
                    Field::Mention => {
                        let in_text = |all: &[String]| all.iter().any(|it| people.contains(it));
                        known(page.mentions.map(in_text))
                    }
                    // Who came between the first and the last isn't in the copy, nor who typed
                    // along. The number of versions goes down when someone deletes one.
                    _ => match (is(page.made_by), is(page.changed_by)) {
                        (Some(true), _) | (_, Some(true)) => Sure::Yes,
                        _ => Sure::Maybe,
                    },
                }
            }
            Test::Label(labels) => {
                let has = |all: &[String]| all.iter().any(|it| labels.contains(&it.to_lowercase()));
                known(page.labels.map(has))
            }
            Test::Space(spaces) => spaces.get(&page.space).copied().unwrap_or(Sure::Maybe),
            Test::Title(titles) => titles.contains(&fold(page.title)).into(),
            Test::TitleHas(words) => words.find(&Seen {
                parts: vec![cut(page.title)],
                whole: true,
            }),
            Test::TextHas(words, narrowed) => {
                let narrowed = narrowed.as_ref();
                let out = narrowed.is_some_and(|ids| !ids.contains(&page.hit()));
                if out && page.has_text && page.labels.is_some() {
                    return Sure::No;
                }
                words.find(&self.words_of(page))
            }
            _ => Sure::Maybe,
        }
    }

    fn below(&self, page: &Page, ids: &[u64]) -> Sure {
        let mut parent = page.parent;
        // While a move is halfway, two pages can be each other's parent.
        for _ in 0..=self.parents.len() {
            match parent {
                Some(Some(id)) if ids.contains(&id) => return Sure::Yes,
                Some(Some(id)) => parent = self.parents.get(&id).copied().flatten(),
                Some(None) => return Sure::No,
                None => return Sure::Maybe,
            }
        }
        Sure::Maybe
    }

    fn words_of(&self, page: &Page) -> Seen {
        let text = page.has_text.then(|| self.pages.text(page.hit())).flatten();
        let whole = text.is_some() && page.labels.is_some();
        let mut parts = vec![cut(page.title)];
        parts.extend(page.labels.into_iter().flatten().map(|label| cut(label)));
        parts.extend(text.map(|text| cut(&text)));
        Seen { parts, whole }
    }
}
