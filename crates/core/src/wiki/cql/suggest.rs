//! What can come next in a query, while someone types it.

use std::ops::Range;

use super::{
    fields::{DATE_FUNCTIONS, Field, TYPES},
    parse::{Place, is_plain, read},
};
use crate::{
    jql::Op,
    query::suggest::{Suggestion, SuggestionKind},
};

#[derive(Clone, PartialEq, Eq)]
pub struct Suggested {
    /// The part of the text that a suggestion takes the place of, in bytes.
    pub replaces: Range<usize>,
    pub now: Vec<Suggestion>,
    /// The field and what was typed, when its values are labels, spaces, people or pages. Those
    /// are for who has the local copy.
    pub values: Option<(String, String)>,
}

/// What fits at the caret, which is a number of bytes.
pub fn suggest(text: &str, at: usize) -> Suggested {
    let at = text.floor_char_boundary(at);
    let (start, typed) = typed(&text[..at]);
    let before = &text[..start];
    // `label = a` could go on with ` and`, but not without the space.
    let glued = before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '"' | '\''));
    let (query, place) = read(before);
    let mut now = Vec::new();
    let mut values = None;
    let mut add = |texts: &[&str], kind| {
        for text in texts {
            if starts_with(text, &typed) {
                now.push(Suggestion {
                    text: text.to_string(),
                    insert: match kind {
                        SuggestionKind::Value if !is_plain(text) => format!("\"{text}\""),
                        _ => text.to_string(),
                    },
                    kind,
                });
            }
        }
    };
    // A mistake before the end isn't about what comes next.
    let at_end = match &query {
        Ok(_) => true,
        Err(error) => before[error.at..].trim().is_empty(),
    };
    match place {
        _ if !at_end || glued => {}
        _ if query.is_ok() => {
            let ordered = query.is_ok_and(|(_, order)| !order.is_empty());
            match ordered {
                true => add(&["asc", "desc"], SuggestionKind::Keyword),
                false => add(&["and", "or", "order by"], SuggestionKind::Keyword),
            }
        }
        Place::Field { not } => {
            let names: Vec<_> = Field::all().map(|(_, name)| name).collect();
            add(&names, SuggestionKind::Field);
            if not {
                add(&["not"], SuggestionKind::Keyword);
            }
        }
        Place::Operator(name) => {
            let all = Field::named(&name).map_or(ALL, Field::operators);
            let all: Vec<_> = all.iter().map(|op| written(*op)).collect();
            add(&all, SuggestionKind::Operator);
        }
        Place::In => add(&["in"], SuggestionKind::Operator),
        Place::Value(name, op) => {
            let field = Field::named(&name);
            let many = matches!(op, Op::In | Op::NotIn);
            let functions: Vec<String> = match field {
                Some(field) if field.is_date() => {
                    DATE_FUNCTIONS.iter().map(|it| format!("{it}()")).collect()
                }
                Some(field) if field.is_person() => vec!["currentUser()".into()],
                Some(Field::Space) if many => vec!["favouriteSpaces()".into()],
                Some(Field::Space) => vec!["currentSpace()".into()],
                _ => Vec::new(),
            };
            let functions: Vec<_> = functions.iter().map(|it| &**it).collect();
            match field {
                Some(Field::Type) => add(&TYPES, SuggestionKind::Value),
                Some(Field::Subtype) => add(&["live"], SuggestionKind::Value),
                Some(Field::SpaceType) => add(&["global", "personal"], SuggestionKind::Value),
                Some(field) if !field.is_date() && !matches!(op, Op::Like | Op::NotLike) => {
                    values = Some((name, typed.clone()));
                }
                _ => {}
            }
            add(&functions, SuggestionKind::Function);
        }
        Place::OrderField => {
            let names = Field::all().filter(|(field, _)| field.sorts());
            let names: Vec<_> = names.map(|(_, name)| name).collect();
            add(&names, SuggestionKind::Field);
        }
        Place::Other => {}
    }
    Suggested {
        replaces: start..at,
        now,
        values,
    }
}

const ALL: &[Op] = &[
    Op::Equal,
    Op::NotEqual,
    Op::Like,
    Op::NotLike,
    Op::Less,
    Op::More,
    Op::AtMost,
    Op::AtLeast,
    Op::In,
    Op::NotIn,
];

fn written(op: Op) -> &'static str {
    match op {
        Op::Equal => "=",
        Op::NotEqual => "!=",
        Op::Less => "<",
        Op::More => ">",
        Op::AtMost => "<=",
        Op::AtLeast => ">=",
        Op::Like => "~",
        Op::NotLike => "!~",
        Op::In | Op::Is => "in",
        Op::NotIn | Op::IsNot => "not in",
    }
}

fn starts_with(text: &str, typed: &str) -> bool {
    let start = text.get(..typed.len());
    start.is_some_and(|start| start.eq_ignore_ascii_case(typed))
}

/// Where the word or the text in quotes that ends here starts, and what it is.
fn typed(before: &str) -> (usize, String) {
    let mut open = None;
    let mut chars = before.char_indices();
    while let Some((at, c)) = chars.next() {
        match open {
            Some((_, quote)) if c == quote => open = None,
            Some(_) if c == '\\' => _ = chars.next(),
            None if matches!(c, '"' | '\'') => open = Some((at, c)),
            _ => {}
        }
    }
    if let Some((at, _)) = open {
        return (at, before[at + 1..].into());
    }
    if before.ends_with('!') {
        return (before.len() - 1, "!".into());
    }
    let word = before.trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.'));
    (word.len(), before[word.len()..].into())
}
