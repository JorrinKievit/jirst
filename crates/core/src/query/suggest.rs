//! What can come next in a query, while someone types it.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::{
    facts::{Index, Named},
    jql::{
        Kind, Names,
        parse::{PREDICATES, Token, in_word, scan},
        pieces::{PieceKind, Place, Walk, pieces},
        quote,
    },
    model::Reference,
};

/// More than this in a list helps nobody.
const MOST: usize = 100;

#[derive(Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// For on the screen.
    pub text: String,
    /// What goes in the query, with quotes where they are needed.
    pub insert: String,
    pub kind: SuggestionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestionKind {
    Field,
    Operator,
    Keyword,
    Function,
    Value,
}

pub struct Asked {
    /// The part of the text that a suggestion takes the place of, in bytes.
    pub replaces: Range<usize>,
    /// What the local copy knows.
    pub now: Vec<Suggestion>,
    /// What to ask Jira as well: the field, what was typed, and a word such as `by` in front of
    /// it. For [`Questions::suggestions`](crate::ask::Questions::suggestions).
    pub ask: Option<(String, String, Option<String>)>,
}

/// The fields and functions that JQL has on a site.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JqlWords {
    fields: Vec<FieldWord>,
    functions: Vec<FunctionWord>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct FieldWord {
    /// As it goes in a query.
    insert: String,
    /// The same without quotes.
    name: String,
    /// Such as `cf[10019]`.
    custom: Option<String>,
    operators: Vec<String>,
    types: Vec<String>,
    /// Jira has suggestions for its values.
    auto: bool,
    sorts: bool,
    searches: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct FunctionWord {
    insert: String,
    /// It stands for several things, so it needs `in`.
    list: bool,
    types: Vec<String>,
}

impl JqlWords {
    /// What `ORDER BY` calls a field. `None` when Jira can't sort by it.
    pub fn sorts_by(&self, field: &Reference) -> Option<&str> {
        let names = field.json["clauseNames"].as_array()?;
        let is_it = |word: &&FieldWord| {
            let mut names = names.iter().filter_map(Json::as_str);
            names.any(|name| {
                name.eq_ignore_ascii_case(&word.name) || Some(name) == word.custom.as_deref()
            })
        };
        let word = self.fields.iter().filter(|it| it.sorts).find(is_it)?;
        // Two custom fields can have the same name.
        Some(word.custom.as_deref().unwrap_or(&word.insert))
    }

    /// Reads Jira's answer. `None` when it isn't one.
    pub(crate) fn of(answer: &Json) -> Option<JqlWords> {
        // Jira writes these as a text.
        let yes = |value: &Json| value == "true" || value == true;
        let texts = |value: &Json| -> Vec<String> {
            let texts = value.as_array().into_iter().flatten();
            texts.filter_map(Json::as_str).map(String::from).collect()
        };
        let fields = answer["visibleFieldNames"].as_array()?.iter();
        let fields = fields.filter_map(|it| {
            let insert = it["value"].as_str()?;
            Some(FieldWord {
                insert: insert.into(),
                name: unquoted(insert),
                custom: it["cfid"].as_str().map(String::from),
                operators: texts(&it["operators"]),
                types: texts(&it["types"]),
                auto: yes(&it["auto"]),
                sorts: yes(&it["orderable"]),
                searches: yes(&it["searchable"]),
            })
        });
        let functions = answer["visibleFunctionNames"].as_array()?.iter();
        let functions = functions.filter_map(|it| {
            Some(FunctionWord {
                insert: it["value"].as_str()?.into(),
                list: yes(&it["isList"]),
                types: texts(&it["types"]),
            })
        });
        Some(JqlWords {
            fields: fields.collect(),
            functions: functions.collect(),
        })
    }

    fn field(&self, name: &str) -> Option<&FieldWord> {
        let is = |it: &&FieldWord| {
            let custom = it.custom.as_deref();
            // `cf [1]` is read as `cf[1]`, and `Points[Number]` is a longer name for `Points`.
            it.name.eq_ignore_ascii_case(name)
                || custom.is_some_and(|custom| custom.eq_ignore_ascii_case(name))
        };
        let short = name.split_once('[').map_or(name, |(short, _)| short);
        let mut fields = self.fields.iter();
        fields.find(is).or_else(|| {
            let mut fields = self.fields.iter();
            fields.find(|it| it.name.eq_ignore_ascii_case(short))
        })
    }
}

fn unquoted(insert: &str) -> String {
    match scan(insert).as_slice() {
        [one] => match &one.token {
            Some(Token::Quoted(text)) => text.clone(),
            _ => insert.into(),
        },
        _ => insert.into(),
    }
}

/// Jira marks the part that was typed with `<b>`, and writes the rest as html too.
pub(crate) fn without_tags(html: &str) -> String {
    let mut text = html.replace("<b>", "").replace("</b>", "");
    // The last one is the only one that can make another one.
    for (code, c) in [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ] {
        text = text.replace(code, c);
    }
    text
}

/// What fits at the caret, which is a number of bytes.
pub fn suggest(text: &str, caret: usize, words: &JqlWords, names: &Names, index: &Index) -> Asked {
    let caret = text.floor_char_boundary(caret);
    let before = &text[..caret];
    let last = scan(before).pop().filter(|last| last.range.end == caret);
    let (start, typed) = match last.map(|last| (last.range.start, last.token)) {
        Some((start, Some(Token::Word(typed) | Token::Quoted(typed)))) => (start, typed),
        // The start of `!=` or `!~`.
        Some((start, Some(Token::Symbol("!")))) => (start, "!".into()),
        _ => (caret, String::new()),
    };
    let walk = Walk::over(&text[..start]);
    if typed == "!" && walk.place != Place::Operator {
        return Asked {
            replaces: caret..caret,
            now: Vec::new(),
            ask: None,
        };
    }
    let mut finder = Finder {
        typed: typed.to_lowercase(),
        words,
        names,
        index,
        found: Vec::new(),
    };
    let ask = finder.at(&walk);
    Asked {
        replaces: start..end_of(text, start, caret),
        now: finder.best(),
        ask: ask.map(|(field, predicate)| (field, typed, predicate)),
    }
}

/// Where the word that the caret is in ends.
fn end_of(text: &str, start: usize, caret: usize) -> usize {
    if start == caret {
        return caret;
    }
    let after = &text[caret..];
    let first = text[start..].chars().next();
    let Some(quote) = first.filter(|first| matches!(first, '"' | '\'' | '!')) else {
        let end = after.find(|c| !in_word(c));
        return caret + end.unwrap_or(after.len());
    };
    if first == Some('!') {
        // It can be in front of the rest of `!=`.
        return caret + usize::from(after.starts_with(['=', '~']));
    }
    let closed = scan(&text[start..caret]).pop().is_some_and(|it| !it.open);
    // With an even number of quotes after it, those belong to each other, and this one isn't
    // closed yet.
    if closed || after.matches(quote).count() % 2 == 0 {
        return caret;
    }
    caret + after.find(quote).map_or(0, |at| at + 1)
}

struct Finder<'a> {
    /// In lower case.
    typed: String,
    words: &'a JqlWords,
    names: &'a Names,
    index: &'a Index,
    /// With how well each fits. The lowest is the best.
    found: Vec<(u8, Suggestion)>,
}

impl Finder<'_> {
    /// How well a name fits what was typed. The lowest is the best.
    fn fit(&self, name: &str) -> Option<u8> {
        if self.typed.is_empty() {
            return Some(0);
        }
        let name = name.to_lowercase();
        let mut found = name.match_indices(&self.typed);
        // At the start of a word.
        found.find_map(|(at, _)| match name[..at].chars().next_back() {
            None => Some(0),
            Some(before) => (!before.is_alphanumeric()).then_some(1),
        })
    }

    /// The ones that fit best, by name. There can be thousands, and the index has no order.
    fn best_named<'n>(&self, all: impl Iterator<Item = &'n Named>) -> Vec<&'n Named> {
        let fits = all.filter_map(|it| Some((self.fit(&it.name)?, &*it.name, &*it.id, it)));
        let mut fits: Vec<_> = fits.collect();
        let order = |it: &(u8, &'n str, &'n str, &'n Named)| (it.0, it.1, it.2);
        if fits.len() > MOST {
            // Someone can come once per field.
            let most = (4 * MOST).min(fits.len() - 1);
            fits.select_nth_unstable_by_key(most, order);
            fits.truncate(most);
        }
        fits.sort_unstable_by_key(order);
        fits.into_iter().map(|(.., it)| it).collect()
    }

    fn add(&mut self, text: &str, insert: &str, kind: SuggestionKind) {
        let places = [text, insert.trim_matches('"')].map(|name| self.fit(name));
        if let Some(place) = places.into_iter().flatten().min() {
            let suggestion = Suggestion {
                text: text.into(),
                insert: insert.into(),
                kind,
            };
            self.found.push((place, suggestion));
        }
    }

    /// Words only from their start: nobody looks for `ORDER BY` with "by".
    fn add_words(&mut self, words: &[&str], kind: SuggestionKind) {
        for word in words {
            if word.to_lowercase().starts_with(&self.typed) {
                self.add(word, word, kind);
            }
        }
    }

    fn best(mut self) -> Vec<Suggestion> {
        self.found.sort_by_key(|(place, _)| *place);
        let mut seen = HashSet::new();
        let all = self.found.into_iter().map(|(_, suggestion)| suggestion);
        all.filter(|it| seen.insert(it.insert.clone()))
            .take(MOST)
            .collect()
    }

    /// Finds what fits here. Gives the field to ask Jira about, and the word before the value.
    fn at(&mut self, walk: &Walk) -> Option<(String, Option<String>)> {
        use SuggestionKind::{Field, Keyword, Operator};
        match walk.place {
            Place::Field => {
                for field in self.words.fields.iter().filter(|it| it.searches) {
                    self.add(&field.name, &field.insert, Field);
                }
                self.add_words(&["NOT"], Keyword);
                if !walk.started {
                    self.add_words(&["ORDER BY"], Keyword);
                }
            }
            Place::Operator => {
                let field = self.words.field(&walk.field)?;
                // Jira gives them in no order at all.
                const ORDER: [&str; 17] = [
                    "=",
                    "!=",
                    "in",
                    "not in",
                    "is",
                    "is not",
                    "~",
                    "!~",
                    ">",
                    ">=",
                    "<",
                    "<=",
                    "was",
                    "was in",
                    "was not",
                    "was not in",
                    "changed",
                ];
                for op in ORDER
                    .iter()
                    .filter(|op| field.operators.iter().any(|it| it == *op))
                {
                    self.add_words(&[op], Operator);
                }
            }
            Place::In => self.add_words(&["in"], Operator),
            Place::Value => return self.values(walk),
            Place::Joint => {
                if walk.history {
                    self.add_words(&PREDICATES, Keyword);
                }
                self.add_words(&["AND", "OR"], Keyword);
                if !walk.in_brackets() {
                    self.add_words(&["ORDER BY"], Keyword);
                }
            }
            Place::By => self.add_words(&["BY"], Keyword),
            Place::OrderField => {
                for field in self.words.fields.iter().filter(|it| it.sorts) {
                    self.add(&field.name, &field.insert, Field);
                }
            }
            Place::Direction => self.add_words(&["ASC", "DESC"], Keyword),
            Place::AfterItem
            | Place::Call
            | Place::Argument
            | Place::AfterArgument
            | Place::AfterDirection
            | Place::InField
            | Place::CloseField => {}
        }
        None
    }

    fn values(&mut self, walk: &Walk) -> Option<(String, Option<String>)> {
        use SuggestionKind::{Function, Keyword, Operator};
        if walk.takes_not() {
            self.add_words(&["not"], Operator);
        }
        if walk.takes_in() {
            self.add_words(&["in"], Operator);
        }
        let word = self.words.field(&walk.field);
        let takes_empty = !matches!(&*walk.op, "<" | ">" | "<=" | ">=" | "~" | "!~");
        if walk.op.starts_with("is") {
            self.add_words(&["EMPTY"], Keyword);
            return None;
        }
        let field = self.names.field_id(&walk.field);
        let types = match walk.predicate {
            None | Some("from" | "to") => {
                if let Some((id, Some(kind))) = field {
                    self.known_values(id, kind);
                }
                word.map(|word| word.types.clone()).unwrap_or_default()
            }
            Some("by") => {
                self.known_values("assignee", Kind::Person);
                vec![USER.into()]
            }
            Some(_) => vec![DATE.into()],
        };
        let takes_list = walk.op.ends_with("in") || walk.in_list();
        for function in &self.words.functions {
            let fits = function.types.iter().any(|it| types.contains(it));
            if fits && (takes_list || !function.list) {
                self.add(&function.insert, &function.insert, Function);
            }
        }
        if takes_empty && walk.predicate.is_none() {
            self.add_words(&["EMPTY"], Keyword);
        }
        let predicate = match walk.predicate {
            None | Some("from" | "to") => None,
            Some("by") => Some("by".to_string()),
            // Dates.
            Some(_) => return None,
        };
        let word = word.filter(|word| word.auto || predicate.is_some())?;
        let name = word.custom.as_ref().unwrap_or(&word.name);
        Some((name.clone(), predicate))
    }

    /// The values that the local copy has for a field.
    fn known_values(&mut self, field: &str, kind: Kind) {
        use SuggestionKind::Value;
        match kind {
            Kind::Sprint => {
                // Only a number is sure to be this one.
                for it in self.names.entries(kind) {
                    self.add(it.name, it.id, Value);
                }
            }
            Kind::Goal | Kind::AtlassianProject => {
                for it in self.names.entries(kind) {
                    self.add(it.name, &quote(it.id), Value);
                }
            }
            Kind::Space => {
                for it in self.names.entries(kind) {
                    let key = it.space.unwrap_or(it.id);
                    self.add(&format!("{} ({key})", it.name), &quote(key), Value);
                }
            }
            Kind::Status
            | Kind::Category
            | Kind::WorkType
            | Kind::Priority
            | Kind::Version { .. }
            | Kind::Component
            | Kind::Filter => {
                // JQL has its own name for some of these, whatever the screen calls them.
                for it in self.names.entries(kind) {
                    self.add(it.name, &quote(it.jql_name), Value);
                }
            }
            Kind::Person => {
                let fields = [field, "assignee", "reporter", "creator"];
                let people = fields.iter().flat_map(|field| self.index.named_in(field));
                for person in self.best_named(people) {
                    self.add(&person.name, &quote(&person.id), Value);
                }
            }
            Kind::Label | Kind::Option => {
                for it in self.best_named(self.index.named_in(field)) {
                    self.add(&it.name, &quote(&it.name), Value);
                }
            }
            Kind::Resolution => {
                self.add("Unresolved", "Unresolved", Value);
                // Its name is only here in the language of the account.
                for it in self.best_named(self.index.named_in(field)) {
                    self.add(&it.name, &quote(&it.id), Value);
                }
            }
            Kind::Level
            | Kind::Number
            | Kind::Time
            | Kind::Day
            | Kind::Parent
            | Kind::ParentEpic
            | Kind::Key
            | Kind::Summary
            | Kind::Rank => {}
        }
    }
}

/// An account id in a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonIn {
    /// In bytes, with the quotes around it.
    pub range: Range<usize>,
    pub id: String,
    /// `None` when no work item here has them.
    pub name: Option<String>,
}

/// Where a query names a person. What can't be an account id is in it too, without a name.
pub fn people(text: &str, names: &Names, index: &Index) -> Vec<PersonIn> {
    // The fields that have people, and what stands for one of them.
    let mut fields = vec!["assignee".to_string(), "reporter".into(), "creator".into()];
    let mut found: Vec<PersonIn> = Vec::new();
    let mut field = String::new();
    let (mut in_field, mut has_people, mut is_person) = (false, false, false);
    for piece in pieces(text) {
        let part = &text[piece.range.clone()];
        match piece.kind {
            PieceKind::Field => {
                // `cf[10019]` is four of them.
                if !in_field {
                    field.clear();
                }
                field += &unquoted(part);
                has_people = false;
                if let Some((id, Some(Kind::Person))) = names.field_id(&field) {
                    has_people = true;
                    if !fields.iter().any(|it| it == id) {
                        fields.push(id.into());
                    }
                }
                is_person = has_people;
            }
            // After `status changed by` too.
            PieceKind::Keyword if PREDICATES.iter().any(|it| part.eq_ignore_ascii_case(it)) => {
                is_person = match part.to_ascii_lowercase().as_str() {
                    "by" => true,
                    "from" | "to" => has_people,
                    _ => false,
                };
            }
            PieceKind::Value | PieceKind::Text if is_person => found.push(PersonIn {
                range: piece.range.clone(),
                id: unquoted(part),
                name: None,
            }),
            _ => {}
        }
        in_field = piece.kind == PieceKind::Field;
    }
    if found.is_empty() {
        return found;
    }
    let mut known: HashMap<&str, &str> = HashMap::new();
    let wanted: HashSet<&str> = found.iter().map(|it| &*it.id).collect();
    for person in fields.iter().flat_map(|field| index.named_in(field)) {
        if wanted.contains(&*person.id) {
            // Someone who got another name has both. Always the same one, so it doesn't flicker.
            let name = known.entry(&person.id).or_insert(&person.name);
            *name = (*name).max(&person.name);
        }
    }
    let real: Vec<_> = found
        .iter()
        .map(|it| known.get(&*it.id).map(|name| name.to_string()))
        .collect();
    for (person, name) in found.iter_mut().zip(real) {
        person.name = name;
    }
    found
}

const USER: &str = "com.atlassian.jira.user.ApplicationUser";
const DATE: &str = "java.util.Date";

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::jql::tests::{Site, edit};

    /// In the shape that the test site gives.
    fn words() -> JqlWords {
        let field = |value: &str, ops: &[&str], kind: &str, auto: bool| {
            let mut field = json!({"value": value, "operators": ops, "types": [kind],
                "searchable": "true", "orderable": "true"});
            if auto {
                field["auto"] = "true".into();
            }
            field
        };
        let equal = ["not in", "=", "in", "!=", "is", "is not"];
        let history = ["was", "changed", "=", "in", "is"];
        let mut points = field("\"Story Points\"", &["<", "="], "java.lang.Number", false);
        points["cfid"] = "cf[10041]".into();
        let mut tags = field("\"B11 tags\"", &equal, "Label", true);
        tags["cfid"] = "cf[10048]".into();
        JqlWords::of(&json!({
            "visibleFieldNames": [
                field("status", &history, "Status", true), field("assignee", &history, USER, true),
                field("created", &["<", ">"], DATE, false), field("labels", &equal, "Label", true),
                field("fixVersion", &equal, "Version", true), field("project", &equal, "Project", true),
                field("Sprint", &equal, "Sprint", true), field("summary", &["~", "!~"], "Text", false),
                points, tags,
            ],
            "visibleFunctionNames": [
                {"value": "currentUser()", "types": [USER]},
                {"value": "membersOf(\"\")", "isList": "true", "types": [USER]},
                {"value": "now()", "types": [DATE]},
                {"value": "openSprints()", "isList": "true", "types": ["Sprint"]},
            ],
        }))
        .unwrap()
    }

    /// `|` is the caret. Gives what comes of the text with each suggestion.
    fn at(site: &Site, text: &str) -> (Vec<String>, Asked) {
        let caret = text.find('|').unwrap();
        let text = text.replace('|', "");
        let asked = suggest(&text, caret, &words(), &site.names, &site.index);
        let now = asked.now.iter().map(|it| it.insert.clone()).collect();
        (now, asked)
    }

    #[test]
    fn sorts_by_a_field() {
        let mut words = words();
        words.fields[3].sorts = false;
        let field = |names: &[&str]| Reference {
            kind: crate::model::RefKind::Field,
            id: "x".into(),
            name: "On screen".into(),
            json: json!({"clauseNames": names}),
        };
        assert_eq!(words.sorts_by(&field(&["Created"])), Some("created"));
        let points = field(&["Story Points", "cf[10041]"]);
        assert_eq!(words.sorts_by(&points), Some("cf[10041]"));
        assert_eq!(words.sorts_by(&field(&["labels"])), None);
        assert_eq!(words.sorts_by(&field(&["unheard of"])), None);
    }

    #[test]
    fn suggests() {
        let site = Site::new();
        for (text, expected) in [
            ("sta|", &["status"][..]),
            ("poi|", &["\"Story Points\""]),
            (
                "NOT s|",
                &["status", "Sprint", "summary", "\"Story Points\""],
            ),
            ("n|", &["NOT"]),
            ("ord|", &["ORDER BY"]),
            ("(ord|", &[]),
            ("status |", &["=", "in", "is", "was", "changed"]),
            ("status !|", &[]),
            ("labels !|", &["!="]),
            ("labels n|", &["not in"]),
            ("labels not |", &["in"]),
            ("cf[10041] |", &["=", "<"]),
            ("\"Story Points[Number]\" |", &["=", "<"]),
            ("labels is |", &["not", "EMPTY"]),
            ("labels is not |", &["EMPTY"]),
            ("status = don|", &["Done"]),
            // What the screen calls it, and what a query calls it.
            ("status = wordt|", &["\"In Review\""]),
            ("status = \"In pro|", &["\"In Progress\""]),
            ("status in (Done, back|", &["Backlog"]),
            ("status in (Done|)", &["Done"]),
            ("assignee = c|", &["currentUser()"]),
            ("assignee in (c|", &["currentUser()"]),
            ("assignee in m|", &["membersOf(\"\")"]),
            ("created > |", &["now()"]),
            ("labels = quo|", &["quotes"]),
            ("fixVersion = 2|", &["2.0"]),
            ("project = \"b02 k|", &["BTWO"]),
            ("status = Done |", &["AND", "OR", "ORDER BY"]),
            ("(status = Done |", &["AND", "OR"]),
            ("status = Done o|", &["OR", "ORDER BY"]),
            (
                "status changed |",
                &[
                    "after", "before", "by", "during", "from", "on", "to", "AND", "OR", "ORDER BY",
                ],
            ),
            ("status changed by k|", &["70121:kim"]),
            ("status changed to don|", &["Done"]),
            ("status changed after n|", &["now()"]),
            ("status was no|", &["not", "\"To Do\""]),
            ("order |", &["BY"]),
            ("order by crea|", &["created"]),
            ("order by created |", &["ASC", "DESC"]),
            ("order by created desc, sta|", &["status"]),
            ("a = f(|", &[]),
            // Never from the middle of a word.
            ("tus|", &[]),
        ] {
            let (found, _) = at(&site, text);
            assert_eq!(found, expected, "{text}");
        }
        let (all, _) = at(&site, "|");
        assert_eq!(all.len(), words().fields.len() + 2);
        let (sprints, _) = at(&site, "sprint in |");
        assert!(sprints.iter().any(|it| it == "7") && sprints.contains(&"openSprints()".into()));
        assert!(!at(&site, "sprint = |").0.contains(&"openSprints()".into()));
    }

    #[test]
    fn replaces_the_whole_word() {
        let site = Site::new();
        for (text, replaced) in [
            ("sta|tus = Done", "status"),
            ("status = Do|ne AND a = b", "Done"),
            ("status = \"In pro|", "\"In pro"),
            ("status = \"In pro|gress\" AND a = b", "\"In progress\""),
            ("status = \"In pro| AND a = \"b c\"", "\"In pro"),
            ("status = \"Done\"|", "\"Done\""),
            ("status = | AND a = b", ""),
            ("labels =|", ""),
            ("labels !|= a", "!="),
            ("labels !| a", "!"),
            ("labels = 日|本", "日本"),
        ] {
            let (_, asked) = at(&site, text);
            assert_eq!(&text.replace('|', "")[asked.replaces], replaced, "{text}");
        }
        // The caret can't be inside a character.
        let asked = suggest("日", 1, &words(), &site.names, &site.index);
        assert_eq!(asked.replaces, 0..0);
    }

    #[test]
    fn suggestions_from_here_first() {
        let site = Site::with(|json| {
            edit(json, "BELV-1", |fields| {
                fields["assignee"] = json!({"accountId": "1", "displayName": "Alex B"});
                fields["customfield_10048"] = json!(["ex"]);
            });
        });
        let ask = |text: &str| at(&site, text).1.ask;
        let expect = |field: &str, typed: &str, predicate: Option<&str>| {
            Some((field.into(), typed.into(), predicate.map(String::from)))
        };
        assert_eq!(at(&site, "assignee = al|").0, ["1"]);
        assert_eq!(ask("assignee = Al|"), expect("assignee", "Al", None));
        assert_eq!(at(&site, "\"B11 tags\" = e|").0, ["ex", "EMPTY"]);
        assert_eq!(ask("\"B11 tags\" = \"e|"), expect("cf[10048]", "e", None));
        assert_eq!(
            ask("status changed by al|"),
            expect("status", "al", Some("by"))
        );
        assert_eq!(ask("status changed to d|"), expect("status", "d", None));
        for text in [
            "created > |",
            "sta|",
            "status |",
            "status = Done |",
            "status changed after |",
            "status is |",
            "foo = |",
        ] {
            assert_eq!(ask(text), None, "{text}");
        }
    }

    #[test]
    fn people_in_a_query() {
        let site = Site::with(|json| {
            edit(json, "BELV-1", |fields| {
                fields["assignee"] = json!({"accountId": "712020:a-b", "displayName": "Alex B"});
            });
        });
        let find = |text: &str| -> Vec<(String, Option<String>)> {
            let all = people(text, &site.names, &site.index).into_iter();
            all.map(|it| (text[it.range].into(), it.name)).collect()
        };
        let alex = |part: &str| (part.to_string(), Some("Alex B".to_string()));
        for part in ["712020:a-b", "\"712020:a-b\""] {
            for query in [
                format!("assignee = {part}"),
                format!("status = Done and reporter in ({part}, currentUser())"),
                format!("status changed from Done by {part} order by key"),
                format!("assignee changed after -1d from {part}"),
                // Half a query.
                format!("reporter != {part} and ("),
            ] {
                assert_eq!(find(&query), [alex(part)], "{query}");
            }
        }
        assert_eq!(find("assignee = nobody"), [("nobody".into(), None)]);
        for query in [
            "labels = 712020:a-b",
            "status changed by 712020:a-b to 712020:a-b and labels = x",
        ] {
            let found = find(query).len();
            assert_eq!(found, usize::from(query.contains(" by ")), "{query}");
        }
        assert_eq!(find("assignee is EMPTY"), []);
    }

    #[test]
    fn known_values_have_an_order() {
        let site = Site::with(|json| {
            let labels: Vec<_> = (0..500).map(|n| format!("x{n:03}")).collect();
            edit(json, "BELV-1", |fields| fields["labels"] = json!(labels));
        });
        let (found, _) = at(&site, "labels = x|");
        assert_eq!(found.len(), MOST);
        assert!(found[0] == "x000" && found.is_sorted());
    }

    #[test]
    fn suggestion_is_text() {
        for (html, text) in [
            ("<b>Do</b>ne", "Done"),
            (
                "a &lt;b&gt; &amp;lt; &quot;c&quot; d&#39;s",
                "a <b> &lt; \"c\" d's",
            ),
            ("&lt;b&gt;x", "<b>x"),
        ] {
            assert_eq!(without_tags(html), text);
        }
    }

    /// Run with `--release -- --ignored`.
    #[test]
    #[ignore = "measures time, so it needs a release build"]
    fn ten_thousand_in_time() {
        use crate::{jql::parse, query::run};
        use std::time::{Duration, Instant};

        let site = Site::with(|json| {
            let some = json["items"].as_array().unwrap().clone();
            let all = (1..=10_000).map(|id: usize| {
                let mut item = some[id % some.len()].clone();
                item["id"] = id.into();
                item["key"] = format!("BTWO-{id}").into();
                item["fields"]["labels"] = json!([format!("label-{id}")]);
                item
            });
            json["items"] = all.collect();
        });
        let middle = |work: &dyn Fn() -> usize| -> (Duration, usize) {
            let times = (0..20).map(|_| {
                let start = Instant::now();
                let found = work();
                (start.elapsed(), found)
            });
            let mut times: Vec<_> = times.collect();
            times.sort();
            times[10]
        };
        let query = parse("created is not EMPTY ORDER BY status, updated DESC").unwrap();
        let (ran, found) = middle(&|| {
            let results = run(&query, &site.names, &site.index, site.now);
            results.ok().unwrap().ids.len()
        });
        assert_eq!(found, 10_000);
        let words = words();
        let time = |typed: &str| {
            let (time, _) = middle(&|| {
                let asked = suggest(typed, typed.len(), &words, &site.names, &site.index);
                asked.now.len()
            });
            time
        };
        let suggested =
            time("status = Done AND labels in (label-1, label-99").max(time("labels = "));
        println!("ran in {ran:?}, suggested in {suggested:?}");
        assert!(ran.as_millis() < 20 && suggested.as_micros() < 2_000);
    }
}
