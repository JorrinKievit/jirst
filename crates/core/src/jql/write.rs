//! From [`Query`] back to text.

use std::fmt::Write;

use super::{
    Clause, JqlError, Op, Order, Query, Value,
    parse::{is_empty, is_plain, parse},
};

/// Reading this gives the same query again.
pub fn write(query: &Query) -> String {
    let mut text = query.clause.as_ref().map(clause).unwrap_or_default();
    for (at, Order { field, descending }) in query.order.iter().enumerate() {
        text += match at {
            0 if text.is_empty() => "ORDER BY ",
            0 => " ORDER BY ",
            _ => ", ",
        };
        text += &name(field);
        text += match descending {
            None => "",
            Some(false) => " ASC",
            Some(true) => " DESC",
        };
    }
    text
}

/// What both queries find, in the order of the first.
pub fn both(one: &str, other: &str) -> Result<String, JqlError> {
    let (query, other) = (parse(one)?, parse(other)?);
    Ok(write(&Query {
        clause: match (query.clause, other.clause) {
            (Some(one), Some(other)) => {
                let parts = |clause| match clause {
                    Clause::And(all) => all,
                    one => vec![one],
                };
                Some(Clause::And([parts(one), parts(other)].concat()))
            }
            (one, other) => one.or(other),
        },
        order: query.order,
    }))
}

/// A value as it goes in a query, with quotes only where they are needed.
pub fn quote(value: &str) -> String {
    match is_plain(value) {
        true => value.into(),
        false => quoted(value),
    }
}

fn quoted(value: &str) -> String {
    let mut text = String::from('"');
    for c in value.chars() {
        match c {
            '"' | '\\' => text.extend(['\\', c]),
            '\n' => text += "\\n",
            '\r' => text += "\\r",
            '\t' => text += "\\t",
            // All of these fit in four digits.
            c if c.is_control() || c == '\u{feff}' => {
                let _ = write!(text, "\\u{:04x}", c as u32);
            }
            c => text.push(c),
        }
    }
    text + "\""
}

fn name(field: &str) -> String {
    let number = field
        .strip_prefix("cf[")
        .and_then(|rest| rest.strip_suffix(']'));
    let is_id = number.is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    });
    if is_id { field.into() } else { quote(field) }
}

fn clause(it: &Clause) -> String {
    match it {
        Clause::And(parts) => parts.iter().map(inside).collect::<Vec<_>>().join(" AND "),
        Clause::Or(parts) => {
            // `AND` goes first, so it needs no brackets. More of them could be too deep to read.
            let part = |part: &Clause| match part {
                Clause::And(_) => clause(part),
                part => inside(part),
            };
            parts.iter().map(part).collect::<Vec<_>>().join(" OR ")
        }
        Clause::Not(part) => format!("NOT {}", inside(part)),
        Clause::Term {
            field,
            op,
            value: it,
        } => format!("{} {} {}", name(field), operator(*op), value(it)),
        Clause::History {
            field,
            word,
            not,
            list,
            value: it,
            more,
        } => {
            let mut text = format!("{} {}", name(field), word.to_uppercase());
            text += if *not { " NOT" } else { "" };
            text += if *list { " IN" } else { "" };
            if let Some(it) = it {
                let _ = write!(text, " {}", value(it));
            }
            for (word, it) in more {
                let _ = write!(text, " {} {}", word.to_uppercase(), value(it));
            }
            text
        }
    }
}

/// With brackets around anything that has more than one part.
fn inside(it: &Clause) -> String {
    match it {
        Clause::And(_) | Clause::Or(_) => format!("({})", clause(it)),
        _ => clause(it),
    }
}

fn operator(op: Op) -> &'static str {
    match op {
        Op::Equal => "=",
        Op::NotEqual => "!=",
        Op::Less => "<",
        Op::More => ">",
        Op::AtMost => "<=",
        Op::AtLeast => ">=",
        Op::Like => "~",
        Op::NotLike => "!~",
        Op::In => "in",
        Op::NotIn => "not in",
        Op::Is => "is",
        Op::IsNot => "is not",
    }
}

fn value(it: &Value) -> String {
    let list = |all: Vec<String>| format!("({})", all.join(", "));
    match it {
        Value::Word(text) => quote(text),
        // They stay, because `sprint = "1"` isn't `sprint = 1`.
        Value::Quoted(text) => quoted(text),
        Value::Empty => "EMPTY".into(),
        Value::List(all) => list(all.iter().map(value).collect()),
        Value::Function { name, args } => {
            debug_assert!(!is_empty(name));
            format!(
                "{name}{}",
                list(args.iter().map(|arg| quote(arg)).collect())
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_queries() {
        let both = |one, other| both(one, other).unwrap();
        let found = both("a = 1 OR b = 2 ORDER BY c DESC", "d = 3 ORDER BY e");
        assert_eq!(found, "(a = 1 OR b = 2) AND d = 3 ORDER BY c DESC");
        assert_eq!(
            both("a = 1 AND b = 2", "d = 3"),
            "a = 1 AND b = 2 AND d = 3"
        );
        assert_eq!(
            both("ORDER BY c", "d = 3 OR e = 4"),
            "d = 3 OR e = 4 ORDER BY c"
        );
        assert!(super::both("a =", "d = 3").is_err());
    }

    #[test]
    fn write_gives_the_same_query() {
        let json: serde_json::Value = serde_json::from_str(include_str!("answers.json")).unwrap();
        let named = ["answers", "orders"].map(|list| json[list].as_array().unwrap().iter());
        let named = named.into_iter().flatten().map(|it| &it[0]);
        let mut all: Vec<&str> = named
            .chain(json["to_jira"].as_array().unwrap())
            .map(|it| it.as_str().unwrap())
            .collect();
        all.extend([
            "a = 1 AND (b = 2 AND (c = 3 OR d = 4)) OR NOT (e = 5 OR f = 6)",
            "status was not in (a, \"b c\") by currentUser() after \"2026-12-24\" OR x = 1",
            "status changed from \"To Do\" to Done during (startOfDay(\"-1d\"), now())",
            "a = f(\"and\", \"\", 'say \"x\"')",
            r#"a = "back\\slash \u0007 \n""#,
        ]);
        for jql in all {
            // Some of these are there because nobody can read them.
            let Ok(query) = parse(jql) else { continue };
            let written = write(&query);
            let again = parse(&written).unwrap_or_else(|_| panic!("{jql} became {written}"));
            assert!(again == query, "{jql} became {written}");
        }
    }

    #[test]
    fn deep_queries_stay_readable() {
        let deep = (0..60).fold("a = 1".to_string(), |inside, _| {
            format!("b = 1 OR c = 1 AND ({inside} OR d = 1)")
        });
        let query = parse(&deep).unwrap();
        assert!(parse(&write(&query)).unwrap() == query);
    }

    #[test]
    fn quotes_only_where_they_are_needed() {
        for (value, written) in [
            ("Done", "Done"),
            ("-7d", "-7d"),
            ("日本", "日本"),
            ("70121:kim", "70121:kim"),
            ("To Do", "\"To Do\""),
            ("order", "\"order\""),
            ("Empty", "\"Empty\""),
            ("", "\"\""),
            ("-", "\"-\""),
            ("say \"x\"", r#""say \"x\"""#),
            ("a\\b", r#""a\\b""#),
            ("a\u{7}b", r#""a\u0007b""#),
        ] {
            assert_eq!(quote(value), written);
            let query = parse(&format!("a = {written}")).unwrap();
            let Some(Clause::Term { value: read, .. }) = query.clause else {
                panic!("{written}")
            };
            assert!(matches!(read, Value::Word(it) | Value::Quoted(it) if it == value));
        }
        let query = "\"cf[10041]\" = 1 and \"Story Points[Number]\" = 2 order by 'empty'";
        assert_eq!(
            write(&parse(query).unwrap()),
            "cf[10041] = 1 AND \"Story Points[Number]\" = 2 ORDER BY \"empty\""
        );
    }
}
