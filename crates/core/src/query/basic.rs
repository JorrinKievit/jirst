//! Choices instead of JQL: one test per field, that all have to be true.

use std::{collections::HashSet, ops::Range, sync::Arc};

use chrono::{DateTime, Days, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{
    facts::{self, Fact, Facts, Index, Named},
    jql::{Clause, Entry, Kind, Names, Op, Order, Query, Value, category, text},
    model::Reference,
    search,
    store::{Store, StoreError},
};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Basic {
    pub fields: Vec<FieldFilter>,
    /// Words anywhere in the work item.
    pub text: String,
    /// The id of each field, and whether it goes down. The most important first.
    pub order: Vec<(String, bool)>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldFilter {
    /// The id, such as `customfield_10019`.
    pub field: String,
    pub test: Test,
}

/// One choice on screen. A status, work type or priority stands for every id with that name.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub name: String,
    /// A label has its text here, and "Current user" has [`CURRENT_USER`].
    pub ids: Vec<String>,
}

pub const CURRENT_USER: &str = "currentUser()";

/// What a field has to be. `None` in a list is an empty field.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Test {
    /// Without choices, everything passes.
    Any(Vec<Option<Choice>>),
    /// As in JQL, an empty field doesn't pass, whatever the choices are. Without choices,
    /// everything passes.
    NoneOf(Vec<Option<Choice>>),
    Contains(String),
    /// With both days in it.
    Dates {
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
    },
    /// From this long ago until now. The units are those of JQL: `m` for minutes, `h`, `d` and
    /// `w`, and also `M` for months and `y`.
    Last {
        amount: u32,
        unit: char,
    },
    /// From now until this far ahead.
    Next {
        amount: u32,
        unit: char,
    },
    /// From the first to the last day of this week, whenever that is.
    ThisWeek,
    /// With both numbers in it.
    Numbers {
        least: Option<f64>,
        most: Option<f64>,
    },
}

impl Test {
    /// Whether everything passes, because nothing is filled in.
    pub fn is_empty(&self) -> bool {
        match self {
            Test::Any(choices) | Test::NoneOf(choices) => choices.is_empty(),
            Test::Contains(words) => words.trim().is_empty(),
            Test::Dates { from, to } => from.is_none() && to.is_none(),
            Test::Numbers { least, most } => least.is_none() && most.is_none(),
            Test::Last { .. } | Test::Next { .. } | Test::ThisWeek => false,
        }
    }
}

/// These are never in the future, so "the last week" has only a start.
const IN_THE_PAST: [&str; 3] = ["created", "updated", "resolutiondate"];

/// Every field that Basic and the filter panel can offer.
pub fn filterable(fields: &[Reference]) -> Vec<Reference> {
    let wanted = fields.iter().filter(|it| is_filterable(&it.id, &it.json));
    wanted.cloned().collect()
}

pub(crate) fn is_filterable(id: &str, json: &Json) -> bool {
    // The status took the place of this one.
    let old = json["schema"]["custom"] == "com.pyxis.greenhopper.jira:gh-epic-status";
    let listed = !matches!(
        Kind::of(id, json),
        None | Some(Kind::Key | Kind::Level | Kind::Rank | Kind::Filter | Kind::ParentEpic)
    );
    !old && json["searchable"] != false && (listed || is_text(id, json))
}

/// Whether Jira looks for words in this field.
pub(crate) fn is_text(id: &str, json: &Json) -> bool {
    let custom = json["schema"]["custom"].as_str().unwrap_or_default();
    let custom = custom.rsplit(':').next().unwrap_or_default();
    matches!(id, "summary" | "description" | "environment")
        || matches!(custom, "textfield" | "textarea")
}

/// What a query calls a field. Names of custom fields can come twice, and change.
fn name_in_jql(id: &str) -> String {
    match id {
        "issuetype" => "type",
        "fixVersions" => "fixVersion",
        "versions" => "affectedVersion",
        "components" => "component",
        "duedate" => "due",
        "resolutiondate" => "resolved",
        "issuekey" => "key",
        _ => match id.strip_prefix("customfield_") {
            Some(number) => return format!("cf[{number}]"),
            None => id,
        },
    }
    .into()
}

impl Basic {
    /// Says which work items pass. The words are looked up once, in keys, summaries and descriptions.
    pub fn passes<'a>(
        &'a self,
        index: &Index,
        store: Option<&Store>,
        names: &'a Names,
        now: DateTime<Utc>,
    ) -> impl Fn(&Facts) -> bool + use<'a> {
        let found = in_texts(&self.text, index, store);
        move |item| {
            found.as_ref().is_none_or(|it| it.contains(&item.id))
                && self.fields.iter().all(|it| it.matches(item, names, now))
        }
    }

    pub fn to_query(&self) -> Query {
        let mut parts: Vec<_> = self.fields.iter().flat_map(FieldFilter::terms).collect();
        if !self.text.trim().is_empty() {
            parts.push(term("text", Op::Like, Value::Quoted(escape(&self.text))));
        }
        let clause = match parts.len() {
            0 | 1 => parts.pop(),
            _ => Some(Clause::And(parts)),
        };
        let order = self.order.iter().map(|(field, descending)| Order {
            field: name_in_jql(field),
            descending: Some(*descending),
        });
        Query {
            clause,
            order: order.collect(),
        }
    }

    /// `None` when Basic can't show this query. What it gives always means the same.
    pub fn of(query: &Query, names: &Names, index: &Index) -> Option<Basic> {
        let mut basic = Basic::default();
        let mut terms = Vec::new();
        if let Some(clause) = &query.clause {
            flatten(clause, &mut terms)?;
        }
        let mut found: Vec<(String, Vec<Read>)> = Vec::new();
        for (name, op, value) in terms {
            if name.eq_ignore_ascii_case("text") && names.field_id(name).is_none() {
                if op != Op::Like || !basic.text.is_empty() {
                    return None;
                }
                basic.text = unescape(text(value)?)?;
                continue;
            }
            let (field, kind) = field(name, names)?;
            let read = Reader { names, index }.read(&field, kind, op, value)?;
            match found.iter_mut().find(|(id, _)| *id == field) {
                Some((_, all)) => all.push(read),
                None => found.push((field, vec![read])),
            }
        }
        for (field, all) in found {
            let test = combine(&field, all)?;
            basic.fields.push(FieldFilter { field, test });
        }
        for Order {
            field: name,
            descending,
        } in &query.order
        {
            let (field, kind) = field(name, names)?;
            let down = descending.or(goes_down(&field, kind?))?;
            basic.order.push((field, down));
        }
        Some(basic)
    }
}

/// The direction Jira takes when a query doesn't say. `None` when we haven't seen it.
fn goes_down(field: &str, kind: Kind) -> Option<bool> {
    match kind {
        // Only the dates that every site has go down.
        Kind::Time | Kind::Day if field.starts_with("customfield_") => Some(false),
        Kind::Time | Kind::Day | Kind::Priority | Kind::Status | Kind::WorkType => Some(true),
        Kind::Key | Kind::Summary | Kind::Rank => Some(false),
        _ => None,
    }
}

/// The id and kind of a field that we can also write again.
fn field(name: &str, names: &Names) -> Option<(String, Option<Kind>)> {
    let (id, kind) = names.field_id(name)?;
    let (again, _) = names.field_id(&name_in_jql(id))?;
    (again == id).then(|| (id.into(), kind))
}

/// The terms of a query that has nothing else than `AND`.
fn flatten<'q>(clause: &'q Clause, all: &mut Vec<(&'q str, Op, &'q Value)>) -> Option<()> {
    match clause {
        Clause::And(parts) => parts.iter().try_for_each(|part| flatten(part, all)),
        Clause::Term { field, op, value } => {
            all.push((field, *op, value));
            Some(())
        }
        Clause::Or(_) | Clause::Not(_) | Clause::History { .. } => None,
    }
}

/// What one term says. A period can take two of them.
enum Read {
    Whole(Test),
    From(Edge),
    To(Edge),
}

#[derive(Clone, Copy)]
enum Edge {
    /// This day is in it.
    Day(NaiveDate),
    /// So much before now, or after it.
    Away(u32, char),
    Now,
    /// The start or the end of this week.
    Week,
    Number(f64),
}

fn combine(field: &str, all: Vec<Read>) -> Option<Test> {
    let (mut from, mut to) = (None, None);
    let count = all.len();
    for read in all {
        let taken = match read {
            Read::Whole(test) if count == 1 => return Some(test),
            Read::Whole(_) => return None,
            Read::From(edge) => from.replace(edge),
            Read::To(edge) => to.replace(edge),
        };
        if taken.is_some() {
            return None;
        }
    }
    let day = |edge| match edge {
        None => Some(None),
        Some(Edge::Day(day)) => Some(Some(day)),
        Some(_) => None,
    };
    let number = |edge| match edge {
        None => Some(None),
        Some(Edge::Number(number)) => Some(Some(number)),
        Some(_) => None,
    };
    Some(match (from, to) {
        (Some(Edge::Away(amount, unit)), Some(Edge::Now)) => Test::Last { amount, unit },
        (Some(Edge::Away(amount, unit)), None) if IN_THE_PAST.contains(&field) => {
            Test::Last { amount, unit }
        }
        (Some(Edge::Now), Some(Edge::Away(amount, unit))) => Test::Next { amount, unit },
        (Some(Edge::Week), Some(Edge::Week)) => Test::ThisWeek,
        (from, to) => match (day(from), day(to)) {
            (Some(from), Some(to)) => Test::Dates { from, to },
            _ => Test::Numbers {
                least: number(from)?,
                most: number(to)?,
            },
        },
    })
}

pub(crate) struct Reader<'a> {
    pub names: &'a Names,
    pub index: &'a Index,
}

impl Reader<'_> {
    fn read(&self, field: &str, kind: Option<Kind>, op: Op, value: &Value) -> Option<Read> {
        let not = matches!(op, Op::NotEqual | Op::NotIn | Op::IsNot);
        if op == Op::Like {
            // Of other fields, Jira finds names with `~`.
            let words = matches!(kind, None | Some(Kind::Summary));
            let words = words.then(|| text(value)).flatten()?;
            return Some(Read::Whole(Test::Contains(unescape(words)?)));
        }
        let only_empty = matches!(value, Value::Empty)
            && matches!(op, Op::Equal | Op::NotEqual | Op::Is | Op::IsNot);
        if only_empty {
            // Jira does something odd with an empty one of these.
            let odd = [Kind::Key, Kind::ParentEpic, Kind::Space, Kind::Level];
            if kind.is_some_and(|kind| odd.contains(&kind)) {
                return None;
            }
            return Some(Read::Whole(choice_test(not, vec![None])));
        }
        match kind? {
            Kind::Number => {
                let number: f64 = text(value)?.parse().ok()?;
                let number = Some(number).filter(|number| number.is_finite())?;
                match op {
                    Op::AtLeast => Some(Read::From(Edge::Number(number))),
                    Op::AtMost => Some(Read::To(Edge::Number(number))),
                    Op::Equal => Some(Read::Whole(Test::Numbers {
                        least: Some(number),
                        most: Some(number),
                    })),
                    _ => None,
                }
            }
            Kind::Day => period(true, op, value),
            Kind::Time => period(false, op, value),
            kind => {
                let mut values = Vec::new();
                match (op, value) {
                    (Op::Equal | Op::NotEqual, Value::List(_)) => return None,
                    (Op::Equal | Op::NotEqual | Op::In | Op::NotIn, _) => {
                        crate::jql::flat(value, &mut values);
                    }
                    _ => return None,
                }
                let choices = self.choices(field, kind, &values)?;
                Some(Read::Whole(choice_test(not, choices)))
            }
        }
    }

    fn choices(&self, field: &str, kind: Kind, values: &[&Value]) -> Option<Vec<Option<Choice>>> {
        let mut ids: Vec<Option<Arc<str>>> = Vec::new();
        for value in values {
            let found = self.ids(field, kind, value)?;
            for id in found {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        // Something else can have this id as its name, and then Jira finds that one.
        let is_sure = |id: &Arc<str>| {
            let itself = matches!(kind, Kind::Category | Kind::Label | Kind::Person);
            let read = || {
                self.names
                    .ids(self.index, field, kind, &Value::Word(id.to_string()))
            };
            itself || read().is_some_and(|read| matches!(&*read, [one] if one == id))
        };
        // Written again, this one would be the function.
        let odd = |id: &Arc<str>| &**id == CURRENT_USER && kind != Kind::Person;
        if ids.iter().flatten().any(|id| odd(id) || !is_sure(id)) {
            return None;
        }
        Some(self.named(field, kind, &ids))
    }

    /// One choice for every id, or for several statuses, work types or priorities with one name.
    pub fn named(&self, field: &str, kind: Kind, ids: &[Option<Arc<str>>]) -> Vec<Option<Choice>> {
        let entries = self.names.entries(kind);
        let mut done: HashSet<Arc<str>> = HashSet::new();
        let mut choices = Vec::new();
        for id in ids {
            let Some(id) = id else {
                choices.push(None);
                continue;
            };
            if done.contains(id) {
                continue;
            }
            let Some(entry) = entries.iter().find(|it| *it.id == **id) else {
                let name = match &**id {
                    CURRENT_USER => "Current user".into(),
                    id => self.name_in_work_items(field, id),
                };
                let ids = vec![id.to_string()];
                choices.push(Some(Choice { name, ids }));
                continue;
            };
            let same = entries.iter().filter(|it| it.name == entry.name);
            let same: Vec<Arc<str>> = same.map(|it| it.id.into()).collect();
            let one_for_all = is_one_for_all(kind);
            let all_there = same.iter().all(|id| ids.contains(&Some(id.clone())));
            choices.push(Some(if same.len() == 1 || (one_for_all && all_there) {
                done.extend(same.iter().cloned());
                Choice {
                    name: entry.name.into(),
                    ids: same.iter().map(|id| id.to_string()).collect(),
                }
            } else {
                Choice {
                    name: told_apart(entry, &entries),
                    ids: vec![id.to_string()],
                }
            }));
        }
        choices
    }

    /// `None` in the list is an empty field.
    fn ids(&self, field: &str, kind: Kind, value: &Value) -> Option<Vec<Option<Arc<str>>>> {
        match (kind, value) {
            (Kind::Key | Kind::ParentEpic | Kind::Level | Kind::Filter, _) => return None,
            (Kind::Space, Value::Empty) => return None,
            (_, Value::Empty) => return Some(vec![None]),
            (Kind::Person, Value::Function { name, args })
                if name.eq_ignore_ascii_case("currentUser") && args.is_empty() =>
            {
                return Some(vec![Some(CURRENT_USER.into())]);
            }
            _ => {}
        }
        // Other functions stand for something else tomorrow.
        let words = text(value)?;
        if kind == Kind::Resolution && words.eq_ignore_ascii_case("unresolved") {
            return Some(vec![None]);
        }
        if kind == Kind::Category {
            return Some(vec![Some(category(words)?.into())]);
        }
        let found = self.names.ids(self.index, field, kind, value)?;
        if found.is_empty() {
            // A label or person that no work item has. For others the id isn't known.
            let itself = matches!(kind, Kind::Label | Kind::Person);
            return itself.then(|| vec![Some(words.into())]);
        }
        Some(found.into_iter().map(Some).collect())
    }

    /// The name of a person, option, resolution or parent.
    fn name_in_work_items(&self, field: &str, id: &str) -> String {
        let fields = [field, "assignee", "reporter", "creator"];
        if field == "parent" {
            let item = id.parse().ok().and_then(|id| self.index.item(id));
            return item.map_or(id, |item| &item.key).into();
        }
        let mut named = fields.iter().flat_map(|field| self.index.named_in(field));
        let named = named.find(|it| &*it.id == id);
        named.map_or(id, |it| &it.name).into()
    }
}

/// The name of something that isn't the only one with that name.
pub(crate) fn told_apart(entry: &Entry, entries: &[Entry]) -> String {
    // Without a space, only its id tells it from the others.
    let same = |it: &&Entry| it.name == entry.name && it.space == entry.space;
    let which = match entry.space {
        Some(space) if entries.iter().filter(same).count() == 1 => space.into(),
        Some(space) => format!("{space}, {}", entry.id),
        None => entry.id.to_string(),
    };
    format!("{} ({which})", entry.name)
}

/// Whether every space can have its own one with the same name, which people see as one thing.
pub(super) fn is_one_for_all(kind: Kind) -> bool {
    matches!(kind, Kind::Status | Kind::WorkType | Kind::Priority)
}

fn choice_test(not: bool, choices: Vec<Option<Choice>>) -> Test {
    match not {
        true => Test::NoneOf(choices),
        false => Test::Any(choices),
    }
}

/// One side of a period. `whole_days`: the field has no time in it.
fn period(whole_days: bool, op: Op, value: &Value) -> Option<Read> {
    let (from, exact) = match op {
        Op::AtLeast => (true, true),
        Op::More => (true, false),
        Op::AtMost => (false, true),
        Op::Less => (false, false),
        Op::Equal if whole_days => {
            let day = Some(day(text(value)?)?);
            return Some(Read::Whole(Test::Dates { from: day, to: day }));
        }
        _ => return None,
    };
    let away = |edge: Edge| {
        // For a day, `>` leaves out the first one. For a time it is a moment.
        (exact || !whole_days).then_some({
            if from {
                Read::From(edge)
            } else {
                Read::To(edge)
            }
        })
    };
    if let Value::Function { name, args } = value {
        return match (&*name.to_ascii_lowercase(), args.as_slice()) {
            ("now", []) => away(Edge::Now),
            ("startofweek", []) if from => away(Edge::Week),
            ("endofweek", []) if !from => away(Edge::Week),
            ("startofday", [arg]) if from => {
                let (amount, unit) = distance(arg.strip_prefix('-')?, "My")?;
                away(Edge::Away(amount, unit))
            }
            ("endofday", [arg]) if !from => {
                let (amount, unit) = distance(arg, "My")?;
                away(Edge::Away(amount, unit))
            }
            _ => None,
        };
    }
    let words = text(value)?;
    if let Some(day) = day(words) {
        return match (from, exact) {
            (true, true) => Some(Read::From(Edge::Day(day))),
            (false, false) => Some(Read::To(Edge::Day(day.pred_opt()?))),
            // Midnight itself isn't the day.
            _ if !whole_days => None,
            (true, false) => Some(Read::From(Edge::Day(day.succ_opt()?))),
            (false, true) => Some(Read::To(Edge::Day(day))),
        };
    }
    let words = match from {
        true => words.strip_prefix('-')?,
        false => words,
    };
    let (amount, unit) = distance(words, "mhdw")?;
    away(Edge::Away(amount, unit))
}

fn day(text: &str) -> Option<NaiveDate> {
    facts::date(&text.replace('/', "-"))
}

/// Such as `7d`.
fn distance(text: &str, units: &str) -> Option<(u32, char)> {
    let unit = text.chars().last().filter(|unit| units.contains(*unit))?;
    let amount = &text[..text.len() - 1];
    let digits = (1..=9).contains(&amount.len()) && amount.bytes().all(|b| b.is_ascii_digit());
    Some((digits.then(|| amount.parse().ok())??, unit))
}

/// The start of the last so much, or the end of the next.
fn away(back: bool, amount: u32, unit: char) -> Value {
    let distance = format!("{}{amount}{unit}", if back { "-" } else { "" });
    match unit {
        // Only functions know months and years.
        'M' | 'y' => Value::Function {
            name: if back { "startOfDay" } else { "endOfDay" }.into(),
            args: vec![distance],
        },
        _ => Value::Word(distance),
    }
}

/// A function without arguments, such as `now()`.
fn function(name: &str) -> Value {
    Value::Function {
        name: name.into(),
        args: Vec::new(),
    }
}

fn term(field: &str, op: Op, value: Value) -> Clause {
    let field = field.into();
    Clause::Term { field, op, value }
}

impl FieldFilter {
    fn terms(&self) -> Vec<Clause> {
        let field = &*name_in_jql(&self.field);
        let two = |least: Option<Clause>, most: Option<Clause>| {
            least.into_iter().chain(most).collect::<Vec<_>>()
        };
        match &self.test {
            Test::Any(choices) => choice_term(field, false, choices).into_iter().collect(),
            Test::NoneOf(choices) => choice_term(field, true, choices).into_iter().collect(),
            Test::Contains(words) if words.trim().is_empty() => Vec::new(),
            Test::Contains(words) => {
                vec![term(field, Op::Like, Value::Quoted(escape(words)))]
            }
            Test::Dates { from, to } => {
                let day = |day: NaiveDate| Value::Quoted(day.format("%Y-%m-%d").to_string());
                // The day after it, because a time on the last day is later than that day.
                let after = to.and_then(|to| to.checked_add_days(Days::new(1)));
                two(
                    from.map(|from| term(field, Op::AtLeast, day(from))),
                    after.map(|after| term(field, Op::Less, day(after))),
                )
            }
            Test::Last { amount, unit } => {
                let until = !IN_THE_PAST.contains(&&*self.field);
                two(
                    Some(term(field, Op::AtLeast, away(true, *amount, *unit))),
                    until.then(|| term(field, Op::AtMost, function("now"))),
                )
            }
            Test::Next { amount, unit } => two(
                Some(term(field, Op::AtLeast, function("now"))),
                Some(term(field, Op::AtMost, away(false, *amount, *unit))),
            ),
            Test::ThisWeek => two(
                Some(term(field, Op::AtLeast, function("startOfWeek"))),
                Some(term(field, Op::AtMost, function("endOfWeek"))),
            ),
            Test::Numbers { least, most } => {
                let number = |number: f64| Value::Word(number.to_string());
                two(
                    least.map(|least| term(field, Op::AtLeast, number(least))),
                    most.map(|most| term(field, Op::AtMost, number(most))),
                )
            }
        }
    }

    /// Finds what the JQL of this filter finds, with one difference: Jira looks for words in
    /// other forms too, and this looks for the text itself, only in texts of up to 255 characters.
    /// What `*` and `?` stand for doesn't matter here.
    pub fn matches(&self, item: &Facts, names: &Names, now: DateTime<Utc>) -> bool {
        let field = match &*self.field {
            "statusCategory" => "status",
            field => field,
        };
        let fact = item.get(field);
        match &self.test {
            Test::Any(choices) | Test::NoneOf(choices) if choices.is_empty() => true,
            Test::Any(choices) => match fact {
                None => choices.contains(&None),
                Some(fact) => self.has(fact, choices, names),
            },
            Test::NoneOf(choices) => fact.is_some_and(|fact| !self.has(fact, choices, names)),
            Test::Contains(words) => match fact {
                _ if words.trim().is_empty() => true,
                // Longer texts aren't in the facts, so a board asks Jira about those.
                Some(Fact::Text(text)) => is_about(words, text),
                // A text of only a date.
                Some(Fact::Date(day)) => is_about(words, &day.to_string()),
                _ => false,
            },
            Test::Dates {
                from: None,
                to: None,
            } => true,
            Test::Dates { from, to } => {
                let day = match fact {
                    Some(Fact::Date(day)) => *day,
                    Some(Fact::Time(time)) => time.with_timezone(&names.zone()).date_naive(),
                    _ => return false,
                };
                from.is_none_or(|from| day >= from) && to.is_none_or(|to| day <= to)
            }
            Test::Last { amount, unit } => {
                let until = !IN_THE_PAST.contains(&&*self.field);
                let start = names.moment(&away(true, *amount, *unit), now);
                start.is_some_and(|start| within(fact, names, start, until.then_some(now)))
            }
            Test::Next { amount, unit } => {
                let end = names.moment(&away(false, *amount, *unit), now);
                let start = (now, now.with_timezone(&names.zone()).date_naive());
                end.is_some_and(|end| within(fact, names, start, Some(end.0)))
            }
            Test::ThisWeek => {
                let edge = |name| names.moment(&function(name), now);
                let week = edge("startOfWeek").zip(edge("endOfWeek"));
                week.is_some_and(|(start, end)| within(fact, names, start, Some(end.0)))
            }
            Test::Numbers {
                least: None,
                most: None,
            } => true,
            Test::Numbers { least, most } => match fact {
                Some(Fact::Number(number)) => {
                    least.is_none_or(|least| *number >= least)
                        && most.is_none_or(|most| *number <= most)
                }
                _ => false,
            },
        }
    }

    fn has(&self, fact: &Fact, choices: &[Option<Choice>], names: &Names) -> bool {
        let Fact::Items(items) = fact else {
            return false;
        };
        let is = |item: &Named, id: &str| match id {
            CURRENT_USER if self.field != "labels" => &*item.id == names.account_id(),
            id if self.field == "statusCategory" => names.category_of(&item.id) == Some(id),
            // To Jira, a label in capitals is the same one.
            id if item.id == item.name => item.id.to_lowercase() == id.to_lowercase(),
            id => &*item.id == id,
        };
        let ids = || choices.iter().flatten().flat_map(|choice| &choice.ids);
        items.iter().any(|item| ids().any(|id| is(item, id)))
    }
}

/// Whether a fact lies between two moments. A day counts from its start to its end.
fn within(
    fact: Option<&Fact>,
    names: &Names,
    from: (DateTime<Utc>, NaiveDate),
    to: Option<DateTime<Utc>>,
) -> bool {
    let last_day = to.map(|to| to.with_timezone(&names.zone()).date_naive());
    match fact {
        Some(Fact::Time(time)) => *time >= from.0 && to.is_none_or(|to| *time <= to),
        Some(Fact::Date(day)) => *day >= from.1 && last_day.is_none_or(|to| *day <= to),
        _ => false,
    }
}

/// `None` without choices.
fn choice_term(field: &str, not: bool, choices: &[Option<Choice>]) -> Option<Clause> {
    let mut values = Vec::new();
    for choice in choices {
        match choice {
            None => values.push(Value::Empty),
            Some(choice) => values.extend(choice.ids.iter().map(|id| match &**id {
                CURRENT_USER if field != "labels" => Value::Function {
                    name: "currentUser".into(),
                    args: Vec::new(),
                },
                id => Value::Word(id.into()),
            })),
        }
    }
    let one = if values.len() == 1 {
        values.pop()
    } else {
        None
    };
    let (op, value) = match (one, not) {
        (Some(Value::Empty), false) => (Op::Is, Value::Empty),
        (Some(Value::Empty), true) => (Op::IsNot, Value::Empty),
        (Some(value), false) => (Op::Equal, value),
        (Some(value), true) => (Op::NotEqual, value),
        (None, _) if values.is_empty() => return None,
        (None, false) => (Op::In, Value::List(values)),
        (None, true) => (Op::NotIn, Value::List(values)),
    };
    Some(term(field, op, value))
}

/// A part of what someone typed.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    And,
    Or,
    Not,
    /// `+` in front of a word.
    Plus,
    /// `-` in front of a word.
    Minus,
    Word,
    /// With the quotes around it.
    Phrase,
}

/// Reads typed words as Jira does. An operator without words on the sides where it needs them is an
/// error there, so here that is a word.
fn parts_of(words: &str) -> Vec<(Range<usize>, Part)> {
    // One that isn't closed is only a character.
    let has_phrases = words.matches('"').count().is_multiple_of(2);
    let is_quote = |c: char| has_phrases && c == '"';
    let mut all: Vec<(Range<usize>, Part)> = Vec::new();
    let mut at = 0;
    while let Some(c) = words[at..].chars().next() {
        let rest = &words[at..];
        if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        }
        let next = rest[c.len_utf8()..].chars().next();
        let before_word = next.is_some_and(|next| next.is_alphanumeric() || is_quote(next));
        let (length, part) = match c {
            '"' if has_phrases => {
                let end = rest[1..].find('"').map_or(rest.len(), |end| end + 2);
                (end, Part::Phrase)
            }
            '+' if before_word => (1, Part::Plus),
            '-' if before_word => (1, Part::Minus),
            _ => {
                let end = rest.find(|c: char| c.is_whitespace() || is_quote(c));
                let end = end.unwrap_or(rest.len());
                let part = match &rest[..end] {
                    "AND" => Part::And,
                    "OR" => Part::Or,
                    "NOT" => Part::Not,
                    _ => Part::Word,
                };
                (end, part)
            }
        };
        all.push((at..at + length, part));
        at += length;
    }
    for at in 0..all.len() {
        let part = |at: usize| all.get(at).map(|it| it.1);
        let is_word = |at: usize| {
            all.get(at).is_some_and(|(place, part)| {
                let word = &words[place.clone()];
                let has_letters = word.contains(char::is_alphanumeric);
                let is_anything = word.chars().all(|c| matches!(c, '*' | '?'));
                matches!(part, Part::Word | Part::Phrase) && (has_letters || is_anything)
            })
        };
        let before = at.checked_sub(1);
        let works = match all[at].1 {
            Part::Word | Part::Phrase => true,
            Part::Not => is_word(at + 1),
            Part::Plus | Part::Minus => is_word(at + 1) && before.and_then(part) != Some(Part::Not),
            Part::And | Part::Or => {
                let is_turned = matches!(part(at + 1), Some(Part::Not | Part::Plus | Part::Minus));
                before.is_some_and(is_word) && is_word(at + 1 + usize::from(is_turned))
            }
        };
        if !works {
            all[at].1 = Part::Word;
        }
    }
    all
}

#[derive(Clone, Copy, PartialEq)]
enum Need {
    Must,
    /// One of these, when nothing has to be there.
    May,
    Never,
}

/// The words of what someone typed, without the operators, and what each has to be. `AND` and `OR`
/// say something about the words on both sides, whatever comes further on.
fn needs(words: &str) -> Vec<(Need, Part, &str)> {
    let parts = parts_of(words);
    let mut needs: Vec<(Need, Part, &str)> = Vec::new();
    for (at, (place, part)) in parts.iter().enumerate() {
        if !matches!(part, Part::Word | Part::Phrase) {
            continue;
        }
        let before = |back: usize| at.checked_sub(back).map(|at| parts[at].1);
        let is_turned = matches!(before(1), Some(Part::Not | Part::Plus | Part::Minus));
        let joined = before(1 + usize::from(is_turned));
        if let Some((need, ..)) = needs.last_mut().filter(|it| it.0 != Need::Never) {
            match joined {
                Some(Part::And) => *need = Need::Must,
                Some(Part::Or) => *need = Need::May,
                _ => {}
            }
        }
        let need = match (before(1), joined) {
            (Some(Part::Not | Part::Minus), _) => Need::Never,
            (_, Some(Part::Or)) => Need::May,
            _ => Need::Must,
        };
        needs.push((need, *part, &words[place.clone()]));
    }
    needs
}

/// Whether a text with these words, and not the others, is what someone looks for.
fn is_met(all: impl Iterator<Item = (Need, bool)> + Clone) -> bool {
    let of = |need: Need| all.clone().filter(move |it| it.0 == need).map(|it| it.1);
    let has_must = of(Need::Must).next().is_some();
    of(Need::Must).all(|has| has)
        && !of(Need::Never).any(|has| has)
        && (has_must || of(Need::May).next().is_none() || of(Need::May).any(|has| has))
}

/// Whether Jira would find a text with these words, except that this looks for the letters
/// themselves.
fn is_about(words: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    let has = |part: Part, word: &str| {
        let word = word.to_lowercase();
        let is_cut = |c: char| matches!(c, '*' | '?' | '"');
        match part {
            Part::Phrase => {
                text.contains(word.trim_matches(|c: char| c.is_whitespace() || is_cut(c)))
            }
            _ => word.split(is_cut).all(|piece| text.contains(piece)),
        }
    };
    let needs = needs(words).into_iter();
    let needs: Vec<_> = needs
        .map(|(need, part, word)| (need, has(part, word)))
        .collect();
    is_met(needs.into_iter())
}

/// The work items with these words in their key, summary or description, with the operators that
/// Jira knows. `None` without words.
pub fn in_texts(words: &str, index: &Index, store: Option<&Store>) -> Option<HashSet<u64>> {
    if words.trim().is_empty() {
        return None;
    }
    let found = store.and_then(|store| {
        let is_operator = |part: &Part| !matches!(part, Part::Word | Part::Phrase);
        if !parts_of(words).iter().any(|(_, part)| is_operator(part)) {
            return search::in_texts(words, index, store).ok();
        }
        let needs = needs(words);
        let last = needs.len() - 1;
        let needs = needs
            .into_iter()
            .enumerate()
            .map(|(at, (need, part, word))| {
                // `*` is in every text.
                if !word.contains(char::is_alphanumeric) {
                    return Ok((need, None));
                }
                // Someone can still be typing the last word.
                let is_typing = at == last && need != Need::Never && part == Part::Word;
                let is_start = is_typing || word.ends_with('*');
                let found = search::with_word(word, is_start, index, store)?;
                Ok::<_, StoreError>((need, Some(found)))
            });
        let needs: Vec<_> = needs.collect::<Result<_, _>>().ok()?;
        let has = |id: u64| {
            let has =
                |found: &Option<HashSet<u64>>| found.as_ref().is_none_or(|it| it.contains(&id));
            is_met(needs.iter().map(|(need, found)| (*need, has(found))))
        };
        Some(index.iter().map(|it| it.id).filter(|id| has(*id)).collect())
    });
    // Without an answer nothing is found, also when someone only says what it can't have.
    Some(found.unwrap_or_default())
}

/// These mean something when Jira looks for words. `+`, `-`, `!` and `/` only in front of a word.
const SPECIAL: &str = "+-!&|(){}[]^~:\\/";

/// Typed words as Jira has to get them. `AND`, `OR`, `NOT`, `+`, `-`, `*`, `?` and quotes around
/// words keep their meaning.
fn escape(words: &str) -> String {
    let has_phrases = words.matches('"').count().is_multiple_of(2);
    let (mut text, mut done) = (String::new(), 0);
    for (place, part) in parts_of(words) {
        text.push_str(&words[done..place.start]);
        done = place.end;
        let word = &words[place];
        if !matches!(part, Part::Word | Part::Phrase) {
            text.push_str(word);
            continue;
        }
        if matches!(word, "AND" | "OR" | "NOT") {
            text.push('\\');
        }
        let mut before = ' ';
        for c in word.chars() {
            if is_special(c, before) || (c == '"' && !has_phrases) {
                text.push('\\');
            }
            text.push(c);
            before = c;
        }
    }
    text + &words[done..]
}

fn is_special(c: char, before: char) -> bool {
    let inside_a_word = matches!(c, '+' | '-' | '!' | '/') && !before.is_whitespace();
    SPECIAL.contains(c) && !inside_a_word
}

/// `None` when Basic would write it in another way, because it has more in it than words.
fn unescape(text: &str) -> Option<String> {
    let mut words = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        words.push(if c == '\\' { chars.next()? } else { c });
    }
    (!words.trim().is_empty() && escape(&words) == text).then_some(words)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;
    use crate::{
        jql::{parse, tests::Site, write},
        model::RefKind,
    };

    fn choice(name: &str, ids: &[&str]) -> Option<Choice> {
        Some(Choice {
            name: name.into(),
            ids: ids.iter().map(|id| id.to_string()).collect(),
        })
    }

    fn filter(field: &str, test: Test) -> FieldFilter {
        let field = field.into();
        FieldFilter { field, test }
    }

    fn of(site: &Site, jql: &str) -> Option<Basic> {
        let query = parse(jql).unwrap_or_else(|_| panic!("{jql}"));
        Basic::of(&query, &site.names, &site.index)
    }

    fn day(text: &str) -> Option<NaiveDate> {
        Some(text.parse().unwrap())
    }

    /// The test site has a version with the id of another one as its name. Not here.
    fn clear_site() -> Site {
        Site::with(|json| {
            for it in json["references"]["version"].as_array_mut().unwrap() {
                if it["name"] == "10000" {
                    it["name"] = "5.0".into();
                }
            }
        })
    }

    /// Every test for every kind of field of the test site, with the names it has there.
    fn every_test() -> Vec<FieldFilter> {
        let mut all = Vec::new();
        for (field, one, other) in [
            (
                "status",
                choice("Actief", &["3"]),
                choice("Selected for Development", &["10003"]),
            ),
            (
                "statusCategory",
                choice("Gereed", &["3"]),
                choice("Nog doen", &["2"]),
            ),
            (
                "priority",
                choice("High", &["2"]),
                choice("Highest", &["1"]),
            ),
            (
                "project",
                choice("B02 kanban", &["10001"]),
                choice("B11 jql", &["10008"]),
            ),
            (
                "assignee",
                choice("Current user", &[CURRENT_USER]),
                choice("Kim Sample", &["70121:kim"]),
            ),
            (
                "reporter",
                choice("Kim Sample", &["70121:kim"]),
                choice("5b10a2844c20165700ede21a", &["5b10a2844c20165700ede21a"]),
            ),
            (
                "fixVersions",
                choice("1.0 (BTWO)", &["10000"]),
                choice("2.0", &["10001"]),
            ),
            (
                "labels",
                choice("quotes", &["quotes"]),
                choice("no such \"label\"", &["no such \"label\""]),
            ),
            (
                "customfield_10043",
                choice("Red", &["10020"]),
                choice("10016", &["10022"]),
            ),
            (
                "issuetype",
                choice("Subtaak", &["10009"]),
                choice("Story", &["10004", "10007", "10020", "10026", "10014"]),
            ),
            (
                "components",
                choice("Quote editor (BELV)", &["10002"]),
                choice("10000", &["10003"]),
            ),
            (
                "customfield_10020",
                choice("BELV Sprint A", &["6"]),
                choice("2", &["8"]),
            ),
            (
                "resolution",
                choice("Gereed", &["10000"]),
                choice("Gereed", &["10000"]),
            ),
            (
                "customfield_10047",
                choice("3.0", &["10003"]),
                choice("2.0", &["10001"]),
            ),
            (
                "parent",
                choice("BTWO-1", &["10135"]),
                choice("BTWO-3", &["10137"]),
            ),
        ] {
            let empties = match field {
                "project" => vec![],
                _ => vec![vec![None], vec![one.clone(), None]],
            };
            let mut lists = vec![vec![one.clone()]];
            if other != one {
                lists.push(vec![other, one.clone()]);
            }
            for list in lists.into_iter().chain(empties) {
                all.push(filter(field, Test::Any(list.clone())));
                all.push(filter(field, Test::NoneOf(list)));
            }
        }
        for field in [
            "created",
            "duedate",
            "customfield_10049",
            "customfield_10050",
        ] {
            for (from, to) in [
                (day("2026-12-24"), None),
                (None, day("2026-12-24")),
                (day("2026-12-24"), day("2026-12-24")),
                (day("2026-12-01"), day("2027-01-31")),
            ] {
                all.push(filter(field, Test::Dates { from, to }));
            }
            for (amount, unit) in [(7, 'd'), (2, 'w'), (3, 'h'), (90, 'm'), (1, 'M'), (1, 'y')] {
                all.push(filter(field, Test::Last { amount, unit }));
                all.push(filter(field, Test::Next { amount, unit }));
            }
            all.push(filter(field, Test::ThisWeek));
            all.push(filter(field, Test::Any(vec![None])));
        }
        for (least, most) in [
            (Some(3.0), None),
            (None, Some(-0.5)),
            (Some(3.0), Some(3.0)),
            (Some(-2.0), Some(1e6)),
        ] {
            all.push(filter("customfield_10042", Test::Numbers { least, most }));
        }
        for words in [
            "quotes",
            "a (b) [c]",
            "\"faster quotes\" quo*",
            "5\" pipe",
            "follow-up",
            "NOT this AND that",
            "\"faster quotes\"NOT this",
            "+quotes -panels OR roof",
            "AND this OR",
        ] {
            all.push(filter("summary", Test::Contains(words.into())));
        }
        all
    }

    #[test]
    fn basic_both_ways() {
        let site = clear_site();
        let all = every_test();
        let mut wrong = Vec::new();
        for order in [
            vec![],
            vec![("created".into(), true), ("issuekey".into(), false)],
        ] {
            for one in &all {
                let basic = Basic {
                    fields: vec![one.clone()],
                    text: "some (words)".into(),
                    order: order.clone(),
                };
                let jql = write(&basic.to_query());
                if of(&site, &jql).as_ref() != Some(&basic) {
                    wrong.push(jql);
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));

        // All together, and nothing at all.
        let mut fields = all;
        let mut seen = HashSet::new();
        fields.retain(|it| seen.insert(it.field.clone()));
        let basic = Basic {
            fields,
            ..Basic::default()
        };
        assert!(of(&site, &write(&basic.to_query())) == Some(basic));
        assert!(of(&site, "") == Some(Basic::default()));
        assert_eq!(write(&Basic::default().to_query()), "");
        // Something without a choice isn't in the query.
        let empty = Basic {
            fields: vec![filter("status", Test::Any(Vec::new()))],
            ..Basic::default()
        };
        assert_eq!(write(&empty.to_query()), "");
    }

    #[test]
    fn too_much_for_basic() {
        let site = Site::new();
        for jql in [
            "type = Bug OR type = Epic",
            "NOT (type = Bug)",
            "NOT type = Bug",
            "status was Done",
            "status changed",
            "sprint in openSprints()",
            "assignee in membersOf(a)",
            "filter = 10002",
            "type = Bug AND type = Epic",
            "created >= -7d AND created >= -8d",
            "created >= -7d AND created <= \"2026-12-24\"",
            "created >= startOfWeek()",
            "created >= \"-1w 2d\"",
            "created <= \"2026-12-24\"",
            "created > \"2026-12-24\"",
            "due <= 7d",
            "due >= -7d",
            "\"B11 number\" > 3",
            "key = BTWO-5",
            "parentEpic = BTWO-1",
            "hierarchyLevel = 0",
            "priority > Medium",
            "project = NOPE",
            "status = Gereed",
            "foo = 1",
            "labels = (a)",
            "summary !~ a",
            "summary ~ \"a AND (b)\"",
            "text ~ a AND text ~ b",
            // A version is called 10000, and this one has that as its id.
            "fixVersion in (1.0, 2.0)",
            // An operator that does nothing would be written in another way.
            "summary ~ \"quotes NOT\"",
            "summary ~ \"a \\\\AND b\"",
            "labels = \"currentUser()\"",
            "ORDER BY votes",
            "ORDER BY foo",
        ] {
            assert!(of(&site, jql).is_none(), "{jql}");
        }
    }

    #[test]
    fn reads_what_people_write() {
        let site = clear_site();
        for (jql, written) in [
            (
                "type = Story and (priority = High)",
                "type in (10004, 10007, 10020, 10026, 10014) AND priority = 2",
            ),
            ("project = btwo", "project = 10001"),
            ("fixVersion = 2.0", "fixVersion = 10001"),
            ("resolution = Unresolved", "resolution is EMPTY"),
            ("assignee = $ME", "assignee = 70121:kim"),
            ("due <= 2026-12-24", "due < \"2026-12-25\""),
            ("due > \"2026/12/24\"", "due >= \"2026-12-25\""),
            ("created > -7d", "created >= -7d"),
            ("sprint in (6, 8)", "cf[10020] in (6, 8)"),
            ("\"B11 number\" = 3", "cf[10042] >= 3 AND cf[10042] <= 3"),
            ("summary ~ \"and/or\"", "summary ~ \"and/or\""),
            ("summary ~ \"NOT quotes\"", "summary ~ \"NOT quotes\""),
            (
                "ORDER BY cf[10049], due",
                "ORDER BY cf[10049] ASC, due DESC",
            ),
            ("text ~ a ORDER BY key", "text ~ \"a\" ORDER BY key ASC"),
        ] {
            let jql = jql.replace("$ME", crate::jql::tests::ME);
            let basic = of(&site, &jql).unwrap_or_else(|| panic!("{jql}"));
            assert_eq!(write(&basic.to_query()), written, "{jql}");
        }
    }

    /// Whatever Basic can show means the same after it.
    #[test]
    fn basic_writes_ids() {
        let site = Site::new();
        let mut shown = 0;
        for (jql, _) in site.list("answers") {
            let jql = jql
                .replace("$ME", crate::jql::tests::ME)
                .replace("$NAME", "Kim Sample");
            let Some(basic) = of(&site, &jql) else {
                continue;
            };
            shown += 1;
            let written = write(&basic.to_query());
            assert_eq!(
                site.keys(&written),
                site.keys(&jql),
                "{jql} became {written}"
            );
            assert!(of(&site, &written) == Some(basic), "{jql} became {written}");
        }
        assert!(shown > 150, "{shown}");
    }

    #[test]
    fn one_name_in_two_spaces() {
        let with = |ids: &[&str]| {
            let statuses: Vec<_> = ids
                .iter()
                .map(|id| {
                    let space = if *id == "10010" { "10007" } else { "10008" };
                    json!({"id": id, "name": "Wordt beoordeeld", "json": {
                        "untranslatedName": "In Review", "statusCategory": {"key": "indeterminate"},
                        "scope": {"type": "PROJECT", "project": {"id": space}},
                    }})
                })
                .collect();
            Site::with(move |json| {
                let all = json["references"]["status"].as_array_mut().unwrap();
                all.retain(|it| it["name"] != "Wordt beoordeeld");
                all.extend(statuses);
                for item in json["items"].as_array_mut().unwrap() {
                    item["fields"]["status"] = json!({"id": "10010", "name": "Wordt beoordeeld"});
                }
            })
        };
        let site = with(&["10010", "10011"]);
        let status = |test| Basic {
            fields: vec![filter("status", test)],
            ..Basic::default()
        };
        let both = status(Test::Any(vec![choice(
            "Wordt beoordeeld",
            &["10010", "10011"],
        )]));
        assert_eq!(write(&both.to_query()), "status in (10010, 10011)");
        for jql in ["status in (10010, 10011)", "status = \"In Review\""] {
            assert!(of(&site, jql).as_ref() == Some(&both), "{jql}");
        }
        let one = status(Test::Any(vec![choice(
            "Wordt beoordeeld (BELV)",
            &["10011"],
        )]));
        assert_eq!(write(&one.to_query()), "status = 10011");
        assert!(of(&site, "status = 10011") == Some(one));

        // Two versions with one name are two choices.
        let site = clear_site();
        let versions = Basic {
            fields: vec![filter(
                "fixVersions",
                Test::Any(vec![
                    choice("1.0 (BTWO)", &["10000"]),
                    choice("1.0 (BELV)", &["10002"]),
                ]),
            )],
            ..Basic::default()
        };
        assert!(of(&site, "fixVersion in (10000, 10002)") == Some(versions));

        // The same for components and sprints. Two boards of one space can have the same sprint.
        let site = Site::with(|json| {
            for it in json["items"].as_array_mut().unwrap() {
                it["fields"]["customfield_10020"] = serde_json::Value::Null;
            }
            let sprint = |id: &str, board: u64| json!({"id": id, "name": "Sprint", "json": {"boardId": board, "state": "active"}});
            json["references"]["sprint"] =
                json!([sprint("91", 1), sprint("92", 2), sprint("93", 3)]);
            let board = |id: &str, space: &str| json!({"id": id, "name": "x", "json": {"location": {"projectKey": space}}});
            json["references"]["board"] =
                json!([board("1", "BTWO"), board("2", "BTWO"), board("3", "BELV")]);
        });
        let name = |jql: &str| match &of(&site, jql).unwrap().fields[0].test {
            Test::Any(all) => all[0].clone().unwrap().name,
            _ => panic!("{jql}"),
        };
        assert_eq!(name("component = 10002"), "Quote editor (BELV)");
        assert_eq!(name("sprint = 91"), "Sprint (BTWO, 91)");
        assert_eq!(name("sprint = 93"), "Sprint (BELV)");
    }

    #[test]
    fn field_filter_equals_jql() {
        let site = clear_site();
        let mut compared = 0;
        for one in every_test() {
            // Only Jira looks for words.
            if matches!(one.test, Test::Contains(_)) {
                continue;
            }
            let basic = Basic {
                fields: vec![one.clone()],
                ..Basic::default()
            };
            let jql = write(&basic.to_query());
            let ours = site.index.iter();
            let ours = ours.filter(|item| one.matches(item, &site.names, site.now));
            let ours: BTreeSet<_> = ours.map(|item| item.key.to_string()).collect();
            assert_eq!(ours, site.keys(&jql), "{jql}");
            compared += 1;
        }
        assert!(compared > 90, "{compared}");
        let found = |words: &str| {
            let one = filter("summary", Test::Contains(words.into()));
            let all = site.index.iter();
            all.filter(|item| one.matches(item, &site.names, site.now))
                .count()
        };
        assert!(found("9 THINGS") == 1 && found("") == 38 && found("nonsense") == 0);
        assert!(found("\"9 things\"") == 1 && found("thin* 9") == 1);
        assert!(found("\"9 things*\"") == 1);
        assert!(found("\"things 9\"") == 0 && found("9 nonsense") == 0);
        assert!(found("9 things\"") == 1);

        // A text field can have only a date in it, and the facts have that as a date.
        let one = filter("duedate", Test::Contains("20 -".into()));
        let mut all = site.index.iter();
        assert!(all.any(|item| one.matches(item, &site.names, site.now)));
    }

    #[test]
    fn operators_in_words() {
        for (typed, sent) in [
            ("a AND b OR NOT c", "a AND b OR NOT c"),
            ("+a -b", "+a -b"),
            ("-\"a b\" c", "-\"a b\" c"),
            ("\"a\"-\"b\"", "\"a\"-\"b\""),
            // Without words around them, Jira would find nothing at all.
            ("AND a", "\\AND a"),
            ("a OR", "a \\OR"),
            ("NOT", "\\NOT"),
            ("a AND AND b", "a \\AND AND b"),
            ("NOT -a", "\\NOT -a"),
            ("a - b", "a \\- b"),
            ("a -", "a \\-"),
            ("--a", "\\--a"),
            ("a OR -", "a \\OR \\-"),
            ("a -*", "a \\-*"),
            ("a and b", "a and b"),
            ("follow-up", "follow-up"),
            ("\"a AND -b\"", "\"a AND \\-b\""),
            ("5\" -pipe", "5\\\" -pipe"),
            ("één -écht", "één -écht"),
        ] {
            assert_eq!(escape(typed), sent, "{typed}");
            assert_eq!(unescape(sent).as_deref(), Some(typed), "{typed}");
        }
        // What the test site finds among these five.
        let all = ["alpha beta", "alpha gamma", "beta gamma", "alpha", "delta"];
        for (words, found) in [
            ("alpha beta", &[0][..]),
            ("alpha AND beta", &[0]),
            ("alpha OR delta", &[0, 1, 3, 4]),
            ("alpha beta OR gamma", &[0, 1, 3]),
            ("alpha OR beta gamma", &[1, 2]),
            ("alpha OR beta AND gamma", &[2]),
            ("beta AND gamma OR delta", &[0, 2]),
            ("alpha NOT beta", &[1, 3]),
            ("+alpha -beta", &[1, 3]),
            ("+alpha beta", &[0]),
            ("+alpha OR beta", &[0, 1, 2, 3]),
            ("-beta", &[1, 3, 4]),
            ("-beta -gamma", &[3, 4]),
            ("NOT beta alpha", &[1, 3]),
            ("alpha AND NOT beta", &[1, 3]),
            ("alpha OR NOT beta", &[1, 3]),
            ("delta OR -alpha", &[4]),
            ("-\"alpha beta\" alpha", &[1, 3]),
            ("alpha OR *", &[0, 1, 2, 3, 4]),
        ] {
            let ours = (0..all.len()).filter(|at| is_about(words, all[*at]));
            assert_eq!(ours.collect::<Vec<_>>(), found, "{words}");
        }
    }

    #[test]
    fn filterable_fields() {
        let site = clear_site();
        let fields = site.store.references(RefKind::Field).unwrap();
        let all = filterable(&fields);
        let has = |id: &str| all.iter().any(|field| field.id == id);
        for id in [
            "status",
            "duedate",
            "summary",
            "parent",
            "customfield_10042",
        ] {
            assert!(has(id), "{id}");
        }
        for id in ["issuekey", "votes", "customfield_10019", "thumbnail"] {
            assert!(!has(id), "{id}");
        }
    }

    #[test]
    fn columns_and_groups() {
        let field = |id: &str, kind: &str, items: &str, custom: &str, navigable: bool| {
            let schema = json!({"type": kind, "items": items, "custom": format!("x:{custom}")});
            json!({"id": id, "name": id, "json": {
                "clauseNames": [id], "navigable": navigable, "searchable": false, "schema": schema,
            }})
        };
        let site = Site::with(move |json| {
            let all = json["references"]["field"].as_array_mut().unwrap();
            all.retain(|it| it["id"] != "comment");
            all.extend([
                field("comment", "comments-page", "", "", false),
                field("hidden", "string", "", "", false),
                field("team", "team", "", "atlassian-team", true),
                field("people", "array", "user", "multiuserpicker", true),
                field("link", "string", "", "url", true),
                field("dev", "any", "", "devsummarycf", true),
                field("rank", "any", "", "gh-lexo-rank", true),
                field("long", "string", "", "textarea", true),
            ]);
        });
        let has = |all: Vec<(String, String)>, id: &str| all.iter().any(|it| it.0 == id);
        for (id, column, group, sort) in [
            ("status", true, true, true),
            ("team", true, true, true),
            ("people", true, true, true),
            ("timeoriginalestimate", true, true, true),
            ("link", true, false, true),
            ("summary", true, false, true),
            ("comment", true, false, false),
            ("dev", true, false, false),
            ("long", true, false, false),
            ("description", true, false, false),
            ("votes", true, false, false),
            ("rank", false, false, false),
            ("hidden", false, false, true),
        ] {
            assert_eq!(has(site.names.column_fields(), id), column, "{id}");
            assert_eq!(has(site.names.group_fields(), id), group, "{id}");
            assert_eq!(site.names.can_sort(id), sort, "{id}");
        }
    }

    #[test]
    fn keeps_in_a_setting() {
        let basic = Basic {
            fields: every_test(),
            text: "a".into(),
            order: vec![("created".into(), true)],
        };
        let json = serde_json::to_string(&basic).unwrap();
        assert!(serde_json::from_str::<Basic>(&json).unwrap() == basic);
        assert!(serde_json::from_str::<Basic>("{}").unwrap() == Basic::default());
    }
}
