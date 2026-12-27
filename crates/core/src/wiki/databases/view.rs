//! A view of your own on a database: what is in it, in which order, and with which columns.

use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use super::{Database, Entry, Field, Kind, Ref, SumKind, Tag, Total, Value, sum};
use crate::search::fold;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub name: String,
    pub layout: Layout,
    pub filters: Filter,
    /// The first one counts most.
    pub sorts: Vec<Sort>,
    /// The fields in front. The others follow in the order of Confluence.
    pub order: Vec<String>,
    pub hidden: HashSet<String>,
    pub widths: BTreeMap<String, f32>,
    pub sums: BTreeMap<String, SumKind>,
    /// The field with the picture of a card.
    pub cover: Option<On>,
    /// How large the cards are.
    pub size: CardSize,
    /// The tags of a board, or the date of a calendar or timeline.
    pub group: Option<On>,
    /// The rows of the table don't have their number in front.
    pub without_numbers: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    #[default]
    Table,
    Cards,
    Board,
    Calendar,
    Timeline,
}

/// A field with its name, so Jirst can say which one is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct On {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub on: On,
    pub is_down: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Filter {
    All(Vec<Filter>),
    Any(Vec<Filter>),
    Rule(Rule),
}

impl Default for Filter {
    fn default() -> Self {
        Filter::All(Vec::new())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub on: On,
    pub test: Test,
    pub wanted: Wanted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Test {
    /// For tags and people: exactly these, as in Confluence.
    Is,
    IsNot,
    /// For tags and people: at least one of these.
    Contains,
    Lacks,
    Empty,
    Filled,
    /// For a date: before.
    Less,
    AtMost,
    /// For a date: after.
    More,
    AtLeast,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Wanted {
    /// Someone is still choosing, so the rule does nothing yet.
    #[default]
    Nothing,
    Text(String),
    /// As it is stored, so 5% is 0.05.
    Number(f64),
    Checked(bool),
    Day(NaiveDate),
    /// The ids of tags, people, pages and so on.
    Some(Vec<Tag>),
}

/// Something in a view that can't work any more. The rest of the view goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub field: String,
    pub part: Part,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Filter,
    Sort,
    Sum,
    Cover,
    Group,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Gone,
    /// It is gone, or it is one of the fields that Jirst couldn't read.
    Unknown,
    /// It is another kind of field now, or one that Jirst can't look into.
    Kind,
}

#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub fields: Vec<Arc<Field>>,
    pub entries: Vec<Arc<Entry>>,
    /// By the id of the field, of the entries that are shown.
    pub sums: BTreeMap<String, Total>,
    pub left_out: Vec<LeftOut>,
    /// How many entries aren't shown because a filter needs something that Jirst doesn't know.
    pub unsure: usize,
    /// How many entries aren't in here, nor in the sums, because Jirst couldn't read them.
    pub unread: usize,
}

impl Test {
    /// The ones that someone can choose for a field, the same as in Confluence.
    pub fn all(kind: &Kind) -> &'static [Test] {
        use Test::*;
        match kind {
            Kind::Text | Kind::Summary | Kind::Links | Kind::Tags | Kind::People => {
                &[Is, IsNot, Contains, Lacks, Empty, Filled]
            }
            Kind::WorkItems | Kind::Pages | Kind::Entries => {
                &[Is, IsNot, Contains, Lacks, Empty, Filled]
            }
            Kind::Number | Kind::Date => &[Is, IsNot, Less, AtMost, More, AtLeast, Empty, Filled],
            Kind::Checkbox => &[Is, IsNot],
            Kind::Files => &[Empty, Filled],
            Kind::EntryDetails | Kind::Backlinks | Kind::PageDetails | Kind::PageLabels => &[],
            Kind::PageStatus | Kind::WorkItemDetails | Kind::Unknown(_) => &[],
        }
    }

    fn fits(self, wanted: &Wanted, kind: &Kind) -> bool {
        let is_right = match (wanted, kind) {
            _ if matches!(self, Test::Empty | Test::Filled) => true,
            (Wanted::Nothing, _) => true,
            (Wanted::Text(_), Kind::Text | Kind::Summary | Kind::Links) => true,
            // A part of a name.
            (Wanted::Text(_), Kind::Tags | Kind::People | Kind::WorkItems)
            | (Wanted::Text(_), Kind::Pages | Kind::Entries) => {
                matches!(self, Test::Contains | Test::Lacks)
            }
            (Wanted::Some(_), Kind::Tags | Kind::People | Kind::WorkItems)
            | (Wanted::Some(_), Kind::Pages | Kind::Entries) => true,
            (Wanted::Number(_), Kind::Number)
            | (Wanted::Checked(_), Kind::Checkbox)
            | (Wanted::Day(_), Kind::Date) => true,
            _ => false,
        };
        is_right && Test::all(kind).contains(&self)
    }
}

impl Rule {
    fn is_finished(&self) -> bool {
        match &self.wanted {
            _ if matches!(self.test, Test::Empty | Test::Filled) => true,
            Wanted::Nothing => false,
            Wanted::Text(text) => !text.trim().is_empty(),
            Wanted::Some(all) => !all.is_empty(),
            _ => true,
        }
    }
}

impl View {
    /// Days in filters are days in this time zone.
    pub fn apply(&self, database: &Database, zone: Tz) -> Shown {
        let mut left_out = Vec::new();
        let check = Check::new(&self.filters, database, &mut left_out);
        let mut unsure = 0;
        let kept = database.entries.iter().filter(|entry| {
            let Some(check) = &check else {
                return true;
            };
            let fits = check.fits(entry, database, zone);
            unsure += usize::from(fits.is_none());
            fits == Some(true)
        });
        let mut entries: Vec<_> = kept.cloned().collect();
        self.sort(&mut entries, database, zone, &mut left_out);

        self.check_layout(database, &mut left_out);

        let mut fields = database.fields.clone();
        fields.retain(|it| !self.hidden.contains(&it.id));
        let place = |id: &str| self.order.iter().position(|it| it == id);
        fields.sort_by_cached_key(|it| place(&it.id).unwrap_or(usize::MAX));

        let mut sums = BTreeMap::new();
        for field in &fields {
            let Some(kind) = self.sums.get(&field.id) else {
                continue;
            };
            if SumKind::all(&field.kind).contains(kind) {
                let values = entries.iter().map(|it| it.value(&field.id));
                sums.insert(field.id.clone(), sum(*kind, values));
            } else {
                note(&mut left_out, &field.name, Part::Sum, Why::Kind);
            }
        }
        Shown {
            fields,
            entries,
            sums,
            left_out,
            unsure,
            unread: database.unread,
        }
    }

    /// Whether the cards, the board or the calendar still have their field.
    fn check_layout(&self, database: &Database, left_out: &mut Vec<LeftOut>) {
        let (on, part, kind) = match self.layout {
            Layout::Table => return,
            Layout::Cards => (&self.cover, Part::Cover, Kind::Files),
            Layout::Board => (&self.group, Part::Group, Kind::Tags),
            Layout::Calendar | Layout::Timeline => (&self.group, Part::Group, Kind::Date),
        };
        let field = on
            .as_ref()
            .and_then(|on| found(on, database, part, left_out));
        if let Some(field) = field
            && field.kind != kind
        {
            note(left_out, &field.name, part, Why::Kind);
        }
    }

    fn sort(
        &self,
        entries: &mut Vec<Arc<Entry>>,
        database: &Database,
        zone: Tz,
        left_out: &mut Vec<LeftOut>,
    ) {
        let mut sorts = Vec::new();
        for sort in &self.sorts {
            match found(&sort.on, database, Part::Sort, left_out) {
                Some(field) if can_sort(&field.kind) => sorts.push((field, sort.is_down)),
                Some(field) => note(left_out, &field.name, Part::Sort, Why::Kind),
                None => {}
            }
        }
        if sorts.is_empty() {
            return;
        }
        let keyed = entries.drain(..).map(|entry| {
            let keys = sorts.iter();
            let keys = keys.map(|(field, _)| place(field, entry.value(&field.id), database, zone));
            (keys.collect::<Vec<_>>(), entry)
        });
        let mut keyed: Vec<_> = keyed.collect();
        keyed.sort_by(|(a, _), (b, _)| {
            let each = a.iter().zip(b).zip(&sorts);
            let each = each.map(|((a, b), (_, is_down))| a.compare(b, *is_down));
            each.fold(Ordering::Equal, Ordering::then)
        });
        entries.extend(keyed.into_iter().map(|(_, entry)| entry));
    }
}

fn note(left_out: &mut Vec<LeftOut>, field: &str, part: Part, why: Why) {
    let new = LeftOut {
        field: field.into(),
        part,
        why,
    };
    if !left_out.contains(&new) {
        left_out.push(new);
    }
}

fn found<'a>(
    on: &On,
    database: &'a Database,
    part: Part,
    left_out: &mut Vec<LeftOut>,
) -> Option<&'a Field> {
    let field = database.fields.iter().find(|it| it.id == on.id);
    // Nobody knows which fields there are before Confluence says so.
    if field.is_none() && database.has_fields {
        let why = match database.unread_fields {
            0 => Why::Gone,
            _ => Why::Unknown,
        };
        note(left_out, &on.name, part, why);
    }
    field.map(|it| &**it)
}

/// A filter without the parts that can't work.
enum Check<'a> {
    All(Vec<Check<'a>>),
    Any(Vec<Check<'a>>),
    Rule {
        rule: &'a Rule,
        /// The wanted text as `fold` writes it.
        text: String,
    },
}

impl<'a> Check<'a> {
    /// `None` when there is nothing to check.
    fn new(filter: &'a Filter, database: &Database, left_out: &mut Vec<LeftOut>) -> Option<Self> {
        let mut parts = |all: &'a [Filter]| {
            let parts = all
                .iter()
                .filter_map(|it| Check::new(it, database, left_out));
            Some(parts.collect::<Vec<_>>()).filter(|it| !it.is_empty())
        };
        match filter {
            Filter::All(all) => parts(all).map(Check::All),
            Filter::Any(all) => parts(all).map(Check::Any),
            Filter::Rule(rule) => {
                let field = found(&rule.on, database, Part::Filter, left_out)?;
                if !rule.test.fits(&rule.wanted, &field.kind) {
                    note(left_out, &field.name, Part::Filter, Why::Kind);
                    return None;
                }
                let text = match &rule.wanted {
                    Wanted::Text(text) => fold(text.trim()),
                    _ => String::new(),
                };
                rule.is_finished().then_some(Check::Rule { rule, text })
            }
        }
    }

    /// `None` when something that Jirst doesn't know decides it.
    fn fits(&self, entry: &Entry, database: &Database, zone: Tz) -> Option<bool> {
        let (all, decides) = match self {
            Check::All(all) => (all, false),
            Check::Any(all) => (all, true),
            Check::Rule { rule, text } => {
                return passes(rule, text, entry.value(&rule.on.id), database, zone);
            }
        };
        any(all.iter().map(|it| it.fits(entry, database, zone)), decides)
    }
}

/// Whether one of them is `decides`, and otherwise the opposite. One that isn't known only matters
/// when none of the others decides.
fn any(all: impl Iterator<Item = Option<bool>>, decides: bool) -> Option<bool> {
    let mut result = Some(!decides);
    for one in all {
        match one {
            Some(it) if it == decides => return Some(decides),
            Some(_) => {}
            None => result = None,
        }
    }
    result
}

fn passes(rule: &Rule, text: &str, value: &Value, database: &Database, zone: Tz) -> Option<bool> {
    let is_empty = match value {
        Value::Hidden => return None,
        value => *value == Value::Empty,
    };
    match rule.test {
        Test::Empty => Some(is_empty),
        Test::Filled => Some(!is_empty),
        Test::Is => is(&rule.wanted, text, value, zone),
        Test::IsNot => is(&rule.wanted, text, value, zone).map(|it| !it),
        Test::Contains => contains(&rule.wanted, text, value, database),
        Test::Lacks => contains(&rule.wanted, text, value, database).map(|it| !it),
        _ if is_empty => Some(false),
        test => {
            let order = match (value, &rule.wanted) {
                (Value::Number { value, .. }, Wanted::Number(wanted)) => {
                    value.partial_cmp(wanted)?
                }
                (value, Wanted::Day(wanted)) => day(value, zone)?.cmp(wanted),
                _ => return None,
            };
            Some(match test {
                Test::Less => order.is_lt(),
                Test::AtMost => order.is_le(),
                Test::More => order.is_gt(),
                _ => order.is_ge(),
            })
        }
    }
}

fn day(value: &Value, zone: Tz) -> Option<NaiveDate> {
    match value {
        Value::Day(day) => Some(*day),
        Value::Time(time) => Some(time.with_timezone(&zone).date_naive()),
        _ => None,
    }
}

fn is(wanted: &Wanted, text: &str, value: &Value, zone: Tz) -> Option<bool> {
    let same = |ids: HashSet<Cow<str>>, wanted: &[Tag]| {
        ids == wanted.iter().map(|it| Cow::from(&*it.id)).collect()
    };
    Some(match (value, wanted) {
        (Value::Empty, _) => false,
        (Value::Text { plain, .. }, Wanted::Text(_)) => fold(plain.trim()) == text,
        (Value::Links(links), Wanted::Text(_)) => links
            .iter()
            .any(|it| fold(it.text().trim()) == text || fold(&it.url) == text),
        (Value::Number { value, .. }, Wanted::Number(wanted)) => value == wanted,
        (Value::Checked(value), Wanted::Checked(wanted)) => value == wanted,
        (value, Wanted::Day(wanted)) => day(value, zone)? == *wanted,
        (Value::Tags(tags), Wanted::Some(wanted)) => {
            same(tags.iter().map(|it| Cow::from(&*it.id)).collect(), wanted)
        }
        (Value::Refs(refs), Wanted::Some(wanted)) => {
            same(refs.iter().map(Ref::id).collect(), wanted)
        }
        _ => return None,
    })
}

fn contains(wanted: &Wanted, text: &str, value: &Value, database: &Database) -> Option<bool> {
    let has = |it: &str| fold(it).contains(text);
    let is_wanted = |id: &str, wanted: &[Tag]| wanted.iter().any(|it| it.id == id);
    match (value, wanted) {
        (Value::Empty, _) => Some(false),
        (Value::Text { plain, .. }, Wanted::Text(_)) => Some(has(plain)),
        (Value::Links(links), Wanted::Text(_)) => {
            Some(links.iter().any(|it| has(it.text()) || has(&it.url)))
        }
        (Value::Tags(tags), Wanted::Text(_)) => Some(tags.iter().any(|it| has(&it.label))),
        // One without a name can be the one.
        (Value::Refs(refs), Wanted::Text(_)) => {
            any(refs.iter().map(|it| database.name(it).map(has)), true)
        }
        (Value::Tags(tags), Wanted::Some(wanted)) => {
            Some(tags.iter().any(|it| is_wanted(&it.id, wanted)))
        }
        (Value::Refs(refs), Wanted::Some(wanted)) => {
            Some(refs.iter().any(|it| is_wanted(&it.id(), wanted)))
        }
        _ => None,
    }
}

/// Whether Jirst knows an order for such a field.
pub fn can_sort(kind: &Kind) -> bool {
    Test::all(kind).contains(&Test::Is)
}

enum Key {
    Number(f64),
    Text(String),
    Checked(bool),
    Time(NaiveDate, Option<DateTime<Utc>>),
    /// Places in the options of the field.
    Tags(Vec<usize>),
}

enum Place {
    At(Key),
    /// After what is known, in both directions.
    Unknown,
    /// Last, in both directions.
    Empty,
}

impl Place {
    fn compare(&self, other: &Place, is_down: bool) -> Ordering {
        let (a, b) = match (self, other) {
            (Place::At(a), Place::At(b)) => (a, b),
            _ => return self.rank().cmp(&other.rank()),
        };
        let order = match (a, b) {
            (Key::Number(a), Key::Number(b)) => a.total_cmp(b),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            (Key::Checked(a), Key::Checked(b)) => a.cmp(b),
            (Key::Time(a, a_time), Key::Time(b, b_time)) => a.cmp(b).then(a_time.cmp(b_time)),
            (Key::Tags(a), Key::Tags(b)) => a.cmp(b),
            // Never, because all values of a field are of its kind.
            _ => Ordering::Equal,
        };
        if is_down { order.reverse() } else { order }
    }

    fn rank(&self) -> u8 {
        match self {
            Place::At(_) => 0,
            Place::Unknown => 1,
            Place::Empty => 2,
        }
    }
}

fn place(field: &Field, value: &Value, database: &Database, zone: Tz) -> Place {
    let key = match (&field.kind, value) {
        (_, Value::Empty) => return Place::Empty,
        // Adding makes one of 0 and -0.
        (Kind::Number, Value::Number { value, .. }) => Key::Number(value + 0.0),
        (Kind::Checkbox, Value::Checked(value)) => Key::Checked(*value),
        // A whole day comes before the times on it.
        (Kind::Date, Value::Day(day)) => Key::Time(*day, None),
        (Kind::Date, Value::Time(time)) => {
            Key::Time(time.with_timezone(&zone).date_naive(), Some(time.to_utc()))
        }
        (Kind::Text | Kind::Summary, Value::Text { plain, .. }) => Key::Text(in_order(plain)),
        (Kind::Tags, Value::Tags(tags)) => {
            let at = |tag: &Tag| field.options.iter().position(|it| it.id == tag.id);
            let places = tags.iter().map(|tag| at(tag).unwrap_or(usize::MAX));
            let mut places: Vec<_> = places.collect();
            places.sort_unstable();
            Key::Tags(places)
        }
        // By the link that comes first in the alphabet, as the API of Confluence does.
        (Kind::Links, Value::Links(links)) => {
            let texts = links.iter().map(|it| in_order(it.text()));
            Key::Text(texts.min().unwrap_or_default())
        }
        // In the same way.
        (_, Value::Refs(refs)) => {
            let names = refs.iter().filter_map(|it| database.name(it)).map(in_order);
            match names.min() {
                Some(name) => Key::Text(name),
                None => return Place::Unknown,
            }
        }
        _ => return Place::Unknown,
    };
    Place::At(key)
}

/// A text to compare, where "Item 2" comes before "Item 10" and accents don't count.
fn in_order(text: &str) -> String {
    let text = fold(text.trim());
    if !text.contains(|c: char| c.is_ascii_digit()) {
        return text;
    }
    let mut key = String::with_capacity(text.len() + 4);
    let mut rest = &*text;
    while let Some(first) = rest.chars().next() {
        let is_number = first.is_ascii_digit();
        let end = rest.find(|c: char| c.is_ascii_digit() != is_number);
        let (part, after) = rest.split_at(end.unwrap_or(rest.len()));
        if is_number {
            let digits = part.trim_start_matches('0');
            // The longest number is the largest. The 0 keeps numbers between signs and letters.
            let size = u32::try_from(digits.len()).unwrap_or(u32::MAX).min(0xd7ff);
            key.push('0');
            key.push(char::from_u32(size).unwrap_or_default());
            key.push_str(digits);
        } else {
            key.push_str(part);
        }
        rest = after;
    }
    key
}
