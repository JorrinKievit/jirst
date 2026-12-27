//! The query of a macro as conditions that all have to be true, and back. This is what the form of
//! Confluence can show. Anything else stays CQL.

use chrono::NaiveDate;

use super::params::parts;
use crate::{
    jql::{Clause, Op, Value},
    query::{Choice, Control, FieldFilter, Test, basic::CURRENT_USER},
    wiki::cql,
};

/// The page's own space, as CQL writes it.
pub const CURRENT_SPACE: &str = "currentSpace()";

/// What a condition can be about, in the words of Confluence.
pub const FIELDS: [(&str, &str, Control); 14] = [
    ("label", "Label", Control::Choices),
    ("space", "Space", Control::Choices),
    ("type", "Type", Control::Choices),
    ("title", "Title", Control::Text),
    ("text", "Text", Control::Text),
    ("creator", "Made by", Control::People),
    ("contributor", "Contributor", Control::People),
    ("owner", "Owner", Control::People),
    ("mention", "Mentions", Control::People),
    ("created", "Created", Control::Period),
    ("lastmodified", "Last modified", Control::Period),
    ("ancestor", "All pages below", Control::Choices),
    ("parent", "Directly below", Control::Choices),
    ("lastModifier", "Last changed by", Control::People),
];

/// The conditions of a query. `None` when it says more than conditions can.
pub fn read(text: &str) -> Option<Vec<FieldFilter>> {
    if text.trim().is_empty() {
        return Some(Vec::new());
    }
    let cql = cql::parse(text).ok()?;
    if cql.has_order() {
        return None;
    }
    let clauses = match cql.clause() {
        Clause::And(all) => all.as_slice(),
        one => std::slice::from_ref(one),
    };
    let mut out: Vec<FieldFilter> = Vec::new();
    for clause in clauses {
        let Clause::Term { field, op, value } = clause else {
            return None;
        };
        let (field, _, control) = FIELDS.iter().find(|it| it.0.eq_ignore_ascii_case(field))?;
        let test = test(*control, *op, value)?;
        match out.iter_mut().find(|it| it.field == *field) {
            None => out.push(FieldFilter {
                field: (*field).into(),
                test,
            }),
            // From one day until another is two terms.
            Some(was) => was.test = both(&was.test, &test)?,
        }
    }
    Some(out)
}

/// What "Filter by label" had before there was CQL.
pub(super) const OLD: &[&str] = &[
    "labels", "label", "spaces", "space", "key", "type", "operator", "author",
];

/// The query that says the same as those. `None` when there is none.
pub(super) fn from_old<'a>(stored: impl Fn(&str) -> Option<&'a str>) -> Option<String> {
    let first = |names: &[&str]| names.iter().find_map(|it| stored(it)).unwrap_or_default();
    let mut all = Vec::new();
    let mut add = |field: &str, any: &[String], not: &[String]| {
        let list = |ids: &[String]| {
            ids.iter()
                .map(|it| quoted(it))
                .collect::<Vec<_>>()
                .join(",")
        };
        match any {
            [] => {}
            [one] => all.push(format!("{field} = {}", quoted(one))),
            _ => all.push(format!("{field} in ({})", list(any))),
        }
        match not {
            [] => {}
            [one] => all.push(format!("{field} != {}", quoted(one))),
            _ => all.push(format!("{field} not in ({})", list(not))),
        }
    };
    let split = |text: &str| -> (Vec<String>, Vec<String>) {
        let (not, any): (Vec<_>, Vec<_>) = parts(text).partition(|it| it.starts_with('-'));
        let not = not.iter().map(|it| it[1..].to_string());
        (any.into_iter().map(String::from).collect(), not.collect())
    };
    let is_all = stored("operator") == Some("AND");
    let (labels, not) = split(first(&["labels", "label"]));
    let (needed, any): (Vec<_>, Vec<_>) = labels
        .into_iter()
        .partition(|it| is_all || it.starts_with('+'));
    for one in needed {
        add("label", &[one.trim_start_matches('+').to_string()], &[]);
    }
    add("label", &any, &not);
    let (mut spaces, mut not) = split(first(&["spaces", "space", "key"]));
    spaces.retain(|it| !matches!(&*it.to_lowercase(), "@all" | "*" | "all"));
    for it in spaces.iter_mut().chain(&mut not) {
        if it.eq_ignore_ascii_case("@self") {
            *it = CURRENT_SPACE.into();
        }
        if it.starts_with(['@', '+', '*']) {
            return None;
        }
    }
    add("space", &spaces, &not);
    let (mut kinds, mut not) = split(stored("type").unwrap_or_default());
    // With both, only the first ones count.
    if !kinds.is_empty() {
        not.clear();
    }
    for it in kinds.iter_mut().chain(&mut not) {
        let name = match &*it.to_lowercase() {
            "page" | "pages" => "page",
            "blogpost" | "blog" | "news" | "blogposts" => "blogpost",
            "comment" | "comments" => "comment",
            "attachment" | "attachments" => "attachment",
            "folder" => "folder",
            "whiteboard" => "whiteboard",
            "database" => "database",
            "embed" => "embed",
            _ => return None,
        };
        *it = name.into();
    }
    add("type", &kinds, &not);
    let (people, not) = split(stored("author").unwrap_or_default());
    add("creator", &people, &not);
    Some(all.join(" and "))
}

fn both(a: &Test, b: &Test) -> Option<Test> {
    match (a, b) {
        (Test::ThisWeek, Test::ThisWeek) => Some(Test::ThisWeek),
        (
            Test::Dates { from, to: None },
            Test::Dates {
                from: None,
                to: to @ Some(_),
            },
        )
        | (
            Test::Dates { from: None, to },
            Test::Dates {
                from: from @ Some(_),
                to: None,
            },
        ) => Some(Test::Dates {
            from: *from,
            to: *to,
        }),
        _ => None,
    }
}

fn test(control: Control, op: Op, value: &Value) -> Option<Test> {
    match control {
        Control::Text => match (op, value) {
            (Op::Like, Value::Word(text) | Value::Quoted(text)) => {
                Some(Test::Contains(text.clone()))
            }
            _ => None,
        },
        Control::Period | Control::Dates => {
            if let Value::Function { name, args } = value {
                // Nothing was made after today, so the end of the week says no more.
                match (&**name, op, args.is_empty()) {
                    ("startOfWeek", Op::AtLeast, true) | ("endOfWeek", Op::AtMost, true) => {
                        return Some(Test::ThisWeek);
                    }
                    _ => {}
                }
                let ago = args.first()?.strip_prefix('-')?;
                let unit = ago.chars().next_back()?;
                let amount = ago[..ago.len() - unit.len_utf8()].parse().ok()?;
                let is_last = name == "now" && op == Op::AtLeast && "hdwMy".contains(unit);
                return is_last.then_some(Test::Last { amount, unit });
            }
            let (Value::Word(day) | Value::Quoted(day)) = value else {
                return None;
            };
            let day = Some(NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?);
            match op {
                Op::AtLeast => Some(Test::Dates {
                    from: day,
                    to: None,
                }),
                Op::AtMost => Some(Test::Dates {
                    from: None,
                    to: day,
                }),
                _ => None,
            }
        }
        _ => {
            let values = match value {
                Value::List(all) => all.as_slice(),
                one => std::slice::from_ref(one),
            };
            let one = |value: &Value| {
                let id = match value {
                    Value::Word(id) | Value::Quoted(id) => id.clone(),
                    Value::Function { name, args } if args.is_empty() => format!("{name}()"),
                    _ => return None,
                };
                let is_known = !id.ends_with("()") || [CURRENT_USER, CURRENT_SPACE].contains(&&*id);
                is_known.then(|| {
                    Some(Choice {
                        name: id.clone(),
                        ids: vec![id],
                    })
                })
            };
            let all = values.iter().map(one).collect::<Option<Vec<_>>>()?;
            match op {
                Op::Equal | Op::In => Some(Test::Any(all)),
                Op::NotEqual | Op::NotIn => Some(Test::NoneOf(all)),
                _ => None,
            }
        }
    }
}

fn quoted(text: &str) -> String {
    match [CURRENT_USER, CURRENT_SPACE].contains(&text) {
        true => text.into(),
        false => format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
    }
}

/// The query for these, as the form of Confluence writes it. Conditions that say nothing are left
/// out.
pub fn write(all: &[FieldFilter]) -> String {
    let one = |it: &FieldFilter| {
        if it.test.is_empty() {
            return None;
        }
        let field = &it.field;
        let listed = |all: &[Option<Choice>], one: &str, more: &str| {
            let ids = all.iter().flatten().flat_map(|it| &it.ids);
            let ids: Vec<_> = ids.map(|it| quoted(it)).collect();
            match &ids[..] {
                [] => None,
                [id] => Some(format!("{field} {one} {id}")),
                _ => Some(format!("{field} {more} ({})", ids.join(","))),
            }
        };
        match &it.test {
            Test::Any(all) => listed(all, "=", "in"),
            Test::NoneOf(all) => listed(all, "!=", "not in"),
            Test::Contains(words) => Some(format!("{field} ~ {}", quoted(words.trim()))),
            Test::Dates { from, to } => {
                let from = from.map(|day| format!("{field} >= \"{day}\""));
                let to = to.map(|day| format!("{field} <= \"{day}\""));
                let both: Vec<_> = from.into_iter().chain(to).collect();
                Some(both.join(" and "))
            }
            Test::Last { amount, unit } => Some(format!("{field} >= now(\"-{amount}{unit}\")")),
            Test::Next { amount, unit } => Some(format!(
                "{field} >= now() and {field} <= now(\"{amount}{unit}\")"
            )),
            Test::ThisWeek => Some(format!(
                "{field} >= startOfWeek() and {field} <= endOfWeek()"
            )),
            Test::Numbers { .. } => None,
        }
    };
    all.iter().filter_map(one).collect::<Vec<_>>().join(" and ")
}
