//! Rules that colour a row or cell of a list.

use chrono::{Days, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::{
    board::CardColour,
    facts::{Fact, Facts, Index},
    jql::{Kind, Names},
    query::{Choice, Control, FilterOn},
    rows::WORK,
};

/// A colour for a row or cell while something is true.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct FormatRule {
    pub colour: CardColour,
    /// Otherwise only the cell of its field.
    pub whole_row: bool,
    /// The id, such as `customfield_10019`.
    pub field: String,
    pub when: When,
}

/// As in a filter, an empty field is only found by [`When::Empty`], and by `None` in a list.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum When {
    /// One of these. `None` is an empty field.
    Is(Vec<Option<Choice>>),
    IsNot(Vec<Option<Choice>>),
    Empty,
    Filled,
    Contains(String),
    /// Has a text without this in it.
    Not(String),
    Equals(f64),
    Above(f64),
    Below(f64),
    On(Day),
    Before(Day),
    OnOrBefore(Day),
    After(Day),
    OnOrAfter(Day),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Day {
    Fixed(NaiveDate),
    /// So many days from today, or before it.
    Today(i32),
}

impl Day {
    /// `None` for a day that no calendar has.
    fn date(self, today: NaiveDate) -> Option<NaiveDate> {
        match self {
            Day::Fixed(date) => Some(date),
            Day::Today(days @ 0..) => today.checked_add_days(Days::new(days.unsigned_abs().into())),
            Day::Today(days) => today.checked_sub_days(Days::new(days.unsigned_abs().into())),
        }
    }
}

/// A [`When`] without what someone fills in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhenKind {
    Is,
    IsNot,
    Empty,
    Filled,
    Contains,
    Not,
    Equals,
    Above,
    Below,
    On,
    Before,
    OnOrBefore,
    After,
    OnOrAfter,
}

impl When {
    pub fn kind(&self) -> WhenKind {
        match self {
            When::Is(_) => WhenKind::Is,
            When::IsNot(_) => WhenKind::IsNot,
            When::Empty => WhenKind::Empty,
            When::Filled => WhenKind::Filled,
            When::Contains(_) => WhenKind::Contains,
            When::Not(_) => WhenKind::Not,
            When::Equals(_) => WhenKind::Equals,
            When::Above(_) => WhenKind::Above,
            When::Below(_) => WhenKind::Below,
            When::On(_) => WhenKind::On,
            When::Before(_) => WhenKind::Before,
            When::OnOrBefore(_) => WhenKind::OnOrBefore,
            When::After(_) => WhenKind::After,
            When::OnOrAfter(_) => WhenKind::OnOrAfter,
        }
    }

    fn is_true(&self, field: &str, item: &Facts, names: &Names, today: NaiveDate) -> bool {
        // The category follows the status, also while Jira doesn't have a new one yet.
        let is_category = names.kind_of(field) == Some(Kind::Category);
        let fact = item.get(if is_category { "status" } else { field });
        let has = |choice: &Option<Choice>| match (choice, fact) {
            (None, fact) => fact.is_none(),
            (Some(choice), Some(Fact::Items(all))) => all.iter().any(|it| {
                let id = match is_category {
                    true => names.category_of(&it.id),
                    false => Some(&*it.id),
                };
                choice.ids.iter().any(|one| Some(&**one) == id)
            }),
            _ => false,
        };
        let text = || match fact? {
            // The start is all of it, for a field of one line.
            Fact::Text(text) | Fact::Long(text) => Some(text.to_lowercase()),
            // A text that looks like one of these.
            Fact::Date(date) => Some(date.to_string()),
            Fact::Time(time) => Some(time.to_rfc3339().to_lowercase()),
            _ => None,
        };
        let number = || match fact? {
            Fact::Number(number) => Some(*number),
            _ => None,
        };
        let day = |test: fn(&NaiveDate, &NaiveDate) -> bool, day: &Day| {
            let is = match fact {
                Some(Fact::Date(date)) => Some(*date),
                Some(Fact::Time(time)) => Some(time.with_timezone(&names.zone()).date_naive()),
                _ => None,
            };
            is.zip(day.date(today))
                .is_some_and(|(is, day)| test(&is, &day))
        };
        match self {
            When::Is(choices) => choices.iter().any(has),
            When::IsNot(choices) => fact.is_some() && !choices.iter().any(has),
            When::Empty => fact.is_none(),
            When::Filled => fact.is_some(),
            When::Contains(words) => text().is_some_and(|it| it.contains(&words.to_lowercase())),
            When::Not(words) => text().is_some_and(|it| !it.contains(&words.to_lowercase())),
            When::Equals(than) => number().is_some_and(|it| it == *than),
            When::Above(than) => number().is_some_and(|it| it > *than),
            When::Below(than) => number().is_some_and(|it| it < *than),
            When::On(than) => day(NaiveDate::eq, than),
            When::Before(than) => day(NaiveDate::lt, than),
            When::OnOrBefore(than) => day(NaiveDate::le, than),
            When::After(than) => day(NaiveDate::gt, than),
            When::OnOrAfter(than) => day(NaiveDate::ge, than),
        }
    }
}

/// Fields that always have a value.
const ALWAYS: [&str; 7] = [
    "summary",
    "status",
    "statusCategory",
    "issuetype",
    "project",
    "created",
    "updated",
];

/// Whether a work item can be without this field.
pub fn can_be_empty(field: &str) -> bool {
    !ALWAYS.contains(&field)
}

/// Which conditions fit a field, the usual one first. A list has an empty field among its choices.
pub fn choices(field: &FilterOn) -> Vec<WhenKind> {
    let all: &[WhenKind] = match field.control {
        Control::Choices | Control::People => return vec![WhenKind::Is, WhenKind::IsNot],
        Control::Text => &[WhenKind::Contains, WhenKind::Not],
        // Only its start is in memory.
        Control::LongText => &[],
        Control::Numbers => &[WhenKind::Equals, WhenKind::Above, WhenKind::Below],
        Control::Dates | Control::Period => &[
            WhenKind::Before,
            WhenKind::OnOrBefore,
            WhenKind::On,
            WhenKind::OnOrAfter,
            WhenKind::After,
        ],
    };
    let mut all = all.to_vec();
    if can_be_empty(&field.id) {
        all.extend([WhenKind::Empty, WhenKind::Filled]);
    }
    all
}

/// Whether this column shows the field. The first one shows three.
pub fn shows(column: &str, field: &str) -> bool {
    column == field || column == WORK && matches!(field, "issuetype" | "issuekey" | "summary")
}

/// The colour of a work item in each of these columns, from the first rule that is true. The empty
/// text is a column that only takes the colours of whole rows.
pub fn paint(
    rules: &[FormatRule],
    columns: &[&str],
    item: &Facts,
    names: &Names,
    today: NaiveDate,
) -> Vec<Option<CardColour>> {
    let mut colours = vec![None; columns.len()];
    for rule in rules {
        let is_free = |(at, column): (usize, &&str)| {
            let fits = rule.whole_row || shows(column, &rule.field);
            (fits && colours[at].is_none()).then_some(at)
        };
        let free: Vec<usize> = columns.iter().enumerate().filter_map(is_free).collect();
        if !free.is_empty() && rule.when.is_true(&rule.field, item, names, today) {
            for at in free {
                colours[at] = Some(rule.colour);
            }
        }
    }
    colours
}

/// Why a rule doesn't do what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Misfit {
    /// The field is gone, or is another kind of field now.
    Field,
    /// Everything it looks for is gone. This is the name of the first.
    Choice(String),
    /// No work item has this one now. The rule still works.
    Unused(String),
}

impl Misfit {
    /// Whether the rule can't colour anything any more.
    pub fn stops(&self) -> bool {
        !matches!(self, Misfit::Unused(_))
    }
}

pub fn misfit(rule: &FormatRule, names: &Names, index: &Index) -> Option<Misfit> {
    let fields = names.filter_fields();
    let Some(field) = fields.iter().find(|it| it.id == rule.field) else {
        return Some(Misfit::Field);
    };
    if !choices(field).contains(&rule.when.kind()) {
        return Some(Misfit::Field);
    }
    let (When::Is(wanted) | When::IsNot(wanted)) = &rule.when else {
        return None;
    };
    let entries = names.kind_of(&rule.field);
    let entries = entries.map(|kind| names.entries(kind)).unwrap_or_default();
    let is_here = |choice: &&Choice| {
        let mut ids = choice.ids.iter();
        ids.any(|id| entries.iter().any(|it| it.id == *id) || index.count_in(&rule.field, id) > 0)
    };
    let gone = wanted.iter().flatten().filter(|it| !is_here(it));
    let gone: Vec<&Choice> = gone.collect();
    let name = gone.first()?.name.clone();
    // Of people, labels and options there is no list, so those can still be there.
    let is_certain = !entries.is_empty() && gone.len() == wanted.len();
    Some(match is_certain {
        true => Misfit::Choice(name),
        false => Misfit::Unused(name),
    })
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::{Value, json};

    use super::*;
    use crate::{jql::tests::Site, model::WorkItem, query::possible};

    const PERSON: &str = "customfield_10045";
    const POINTS: &str = "customfield_10016";

    fn today() -> NaiveDate {
        "2026-12-25".parse().unwrap()
    }

    fn item(fields: Value) -> Facts {
        Facts::of(&WorkItem {
            id: 1,
            key: "AB-1".into(),
            space_key: "AB".into(),
            updated: Utc::now(),
            fields,
        })
    }

    fn choice(name: &str, id: &str) -> Option<Choice> {
        let (name, ids) = (name.into(), vec![id.into()]);
        Some(Choice { name, ids })
    }

    fn rule(colour: CardColour, whole_row: bool, field: &str, when: When) -> FormatRule {
        let field = field.into();
        FormatRule {
            colour,
            whole_row,
            field,
            when,
        }
    }

    fn is_true(field: &str, when: When, fields: Value) -> bool {
        let rules = [rule(CardColour::Red, true, field, when)];
        let names = Site::new().names;
        paint(&rules, &[""], &item(fields), &names, today())[0].is_some()
    }

    #[test]
    fn examples_of_jiras_help() {
        use CardColour::*;
        let highest = When::Is(vec![choice("Highest", "1")]);
        let rules = [
            rule(Red, true, "duedate", When::Before(Day::Today(0))),
            rule(Grey, true, "status", When::Is(vec![choice("Blocked", "7")])),
            rule(Yellow, false, "assignee", When::Is(vec![None])),
            rule(Green, true, POINTS, When::Empty),
            rule(Blue, false, "priority", highest),
        ];
        let columns = [WORK, "assignee", "priority"];
        let names = Site::new().names;
        let kim = json!({"accountId": "kim", "displayName": "Kim"});
        let all = |change: Value| {
            let mut fields = json!({
                "assignee": kim, POINTS: 3, "duedate": "2026-12-25",
                "status": {"id": "1", "name": "To do"}, "priority": {"id": "3", "name": "Medium"}
            });
            for (field, value) in change.as_object().unwrap() {
                fields[field] = value.clone();
            }
            paint(&rules, &columns, &item(fields), &names, today())
        };
        assert_eq!(all(json!({})), [None; 3]);
        assert_eq!(all(json!({"duedate": "2026-12-24"})), [Some(Red); 3]);
        let blocked = json!({"status": {"id": "7", "name": "Blocked"}});
        assert_eq!(all(blocked), [Some(Grey); 3]);
        assert_eq!(all(json!({"assignee": null})), [None, Some(Yellow), None]);
        assert_eq!(all(json!({POINTS: null})), [Some(Green); 3]);
        let first = json!({"priority": {"id": "1", "name": "Highest"}});
        assert_eq!(all(first), [None, None, Some(Blue)]);
    }

    #[test]
    fn first_rule_wins() {
        use CardColour::*;
        let highest = When::Is(vec![choice("Highest", "1")]);
        let yellow = rule(Yellow, true, "priority", highest);
        let day = Day::Fixed("2024-10-02".parse().unwrap());
        let green = rule(Green, false, "duedate", When::OnOrBefore(day));
        let both = json!({"duedate": "2024-10-02", "priority": {"id": "1", "name": "Highest"}});
        let names = Site::new().names;
        let paint = |rules: &[FormatRule]| {
            paint(
                rules,
                &[WORK, "duedate"],
                &item(both.clone()),
                &names,
                today(),
            )
        };
        let (row, cell) = (Some(Yellow), Some(Green));
        assert_eq!(paint(&[yellow.clone(), green.clone()]), [row, row]);
        assert_eq!(paint(&[green, yellow]), [row, cell]);
    }

    #[test]
    fn every_field_of_jira() {
        // Some of them are custom fields, and those have made-up names on the site.
        let (label, radio) = ("labels", "customfield_10043");
        let fields = [
            ("Assignee", "assignee"),
            ("Due date", "duedate"),
            ("End date", "customfield_10049"),
            ("Labels", label),
            ("Number", "customfield_10042"),
            ("Paragraphs", "description"),
            ("Priority", "priority"),
            ("Space", "project"),
            ("Reporter", "reporter"),
            ("Radio", radio),
            ("Single user picker", PERSON),
            ("Sprint", "customfield_10020"),
            ("Summary", "summary"),
            ("Start date", "customfield_10015"),
            ("Status", "status"),
            ("Story point estimate", POINTS),
            ("Type", "issuetype"),
        ];
        let all = Site::new().names.filter_fields();
        for (name, id) in fields {
            let field = all.iter().find(|it| it.id == id);
            let field = field.unwrap_or_else(|| panic!("{name} isn't offered"));
            assert!(!choices(field).is_empty(), "{name}");
        }
        let short = FilterOn {
            id: "customfield_1".into(),
            name: "Short text".into(),
            control: Control::Text,
        };
        assert_eq!(choices(&short)[0], WhenKind::Contains);
    }

    #[test]
    fn long_text() {
        let long = |id: &str| FilterOn {
            id: id.into(),
            name: "Description".into(),
            control: Control::LongText,
        };
        let only = [WhenKind::Empty, WhenKind::Filled];
        assert_eq!(choices(&long("description")), only);
        let text = json!([{"type": "paragraph", "content": [{"type": "text", "text": "Hi"}]}]);
        let text = json!({"description": {"type": "doc", "version": 1, "content": text}});
        assert!(is_true("description", When::Filled, text.clone()));
        assert!(!is_true("description", When::Empty, text));
        assert!(is_true("description", When::Empty, json!({})));
    }

    #[test]
    fn texts_and_numbers() {
        let title = || json!({"summary": "Fix the Roof"});
        assert!(is_true("summary", When::Contains("roof".into()), title()));
        assert!(!is_true("summary", When::Not("roof".into()), title()));
        assert!(is_true("summary", When::Not("floor".into()), title()));
        let field = "customfield_1";
        // One line can have more bytes than letters.
        let greek = json!({field: format!("{}ω", "α".repeat(200))});
        assert!(is_true(field, When::Contains("Ω".into()), greek));
        let date = json!({field: "2026-01-02"});
        assert!(is_true(field, When::Contains("01-02".into()), date));
        let three = || json!({POINTS: 3});
        for (when, wanted) in [
            (When::Equals(3.), true),
            (When::Above(2.5), true),
            (When::Above(3.), false),
            (When::Below(3.), false),
            (When::Below(3.5), true),
        ] {
            assert_eq!(is_true(POINTS, when, three()), wanted);
        }
        // An empty field is not below anything.
        assert!(!is_true(POINTS, When::Below(3.), json!({})));
        assert!(!is_true("summary", When::Not("a".into()), json!({})));
    }

    #[test]
    fn days() {
        let due = || json!({"duedate": "2026-12-27"});
        let fixed = |day: &str| Day::Fixed(day.parse().unwrap());
        for (when, wanted) in [
            (When::On(Day::Today(2)), true),
            (When::On(fixed("2026-12-27")), true),
            (When::Before(Day::Today(2)), false),
            (When::OnOrBefore(Day::Today(2)), true),
            (When::After(Day::Today(-1)), true),
            (When::After(fixed("2026-12-27")), false),
            (When::OnOrAfter(fixed("2026-12-27")), true),
            (When::Before(Day::Today(i32::MAX)), false),
        ] {
            assert_eq!(is_true("duedate", when, due()), wanted);
        }
        assert!(!is_true("duedate", When::Before(Day::Today(0)), json!({})));
        // In Amsterdam it is the next day already.
        let late = json!({"created": "2026-12-24T23:30:00.000+0000"});
        assert!(is_true("created", When::On(Day::Today(0)), late));
    }

    #[test]
    fn choices_of_a_list() {
        let labels = || json!({"labels": ["a", "b"]});
        let is = |id: &str| vec![choice(id, id)];
        assert!(is_true("labels", When::Is(is("b")), labels()));
        assert!(!is_true("labels", When::IsNot(is("b")), labels()));
        assert!(is_true("labels", When::IsNot(is("c")), labels()));
        assert!(is_true("labels", When::IsNot(vec![None]), labels()));
        // As in a filter.
        assert!(!is_true("labels", When::IsNot(is("c")), json!({})));
        assert!(is_true(
            "labels",
            When::Is(vec![choice("a", "a"), None]),
            json!({})
        ));
        let done = Site::new().names;
        let done = done
            .entries(Kind::Status)
            .iter()
            .find_map(|it| (done.category_of(it.id) == Some("3")).then(|| it.id.to_string()));
        let done = json!({"status": {"id": done.unwrap(), "name": "Done"}});
        let category = When::Is(vec![choice("Done", "3")]);
        assert!(is_true("statusCategory", category, done));
    }

    #[test]
    fn rule_that_no_longer_fits() {
        let site = Site::new();
        let check = |field: &str, when: When| {
            let rule = rule(CardColour::Red, true, field, when);
            misfit(&rule, &site.names, &site.index)
        };
        assert_eq!(check("duedate", When::Before(Day::Today(0))), None);
        let gone = check("customfield_1", When::Empty);
        assert!(gone.is_some_and(|it| it == Misfit::Field && it.stops()));
        // A field that got another type has the same id.
        assert_eq!(check("duedate", When::Above(3.)), Some(Misfit::Field));
        let low = || choice("Low", "4");
        assert_eq!(check("priority", When::Is(vec![low()])), None);
        let old = || choice("Urgent", "99");
        let gone = check("priority", When::IsNot(vec![old()]));
        assert!(gone.is_some_and(|it| it == Misfit::Choice("Urgent".into()) && it.stops()));
        let half = check("priority", When::Is(vec![low(), old()]));
        assert!(half.is_some_and(|it| it == Misfit::Unused("Urgent".into()) && !it.stops()));
        // Someone without work now can get some later.
        let lee = check("assignee", When::Is(vec![choice("Lee", "lee")]));
        assert_eq!(lee, Some(Misfit::Unused("Lee".into())));
        assert_eq!(check("assignee", When::Is(vec![None])), None);
    }

    /// Also what no work item has now, but nothing of another space.
    #[test]
    fn what_a_space_can_have() {
        let all = |field: &str, space: &str| {
            let site = Site::with(|json| {
                for it in json["references"]["space"].as_array_mut().unwrap() {
                    it["json"]["simplified"] = json!(it["id"] == "10007");
                }
                let scope = json!({"type": "PROJECT", "project": {"id": "10007"}});
                let own = json!({"id": "7", "name": "Blocked", "json": {
                    "id": "7", "name": "Blocked", "scope": scope,
                    "statusCategory": {"key": "indeterminate"}
                }});
                let all = json["references"]["status"].as_array_mut().unwrap();
                all.push(own);
            });
            let all = possible(field, space, &site.names, &site.index);
            all.into_iter().map(|it| it.name).collect::<Vec<_>>()
        };
        let levels = ["Highest", "High", "Medium", "Low", "Lowest"];
        assert_eq!(all("priority", "10001"), levels);
        // Two versions are called 1.0, so that one says which space it is of.
        assert_eq!(all("fixVersions", "10001").len(), 2);
        assert_eq!(all("fixVersions", "10007"), [""; 0]);
        assert_eq!(all("status", "10007"), ["Blocked"]);
        let company = all("status", "10001");
        assert!(company.contains(&"Backlog".into()) && !company.contains(&"Blocked".into()));
        assert_eq!(all("summary", "10001"), [""; 0]);
    }
}
