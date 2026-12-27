//! Templates of Confluence: what one asks, and the text that comes out of it.
//!
//! From a template to a page: `keys`, `ask_words` and `heard` get the words of a template that comes with
//! Confluence, `fill` puts them and the answers in, and Confluence converts the result to ADF. That also makes
//! placeholders of the instructions (`ac:placeholder`).

use std::{collections::HashMap, fmt::Write as _};

use chrono::NaiveDate;
use quick_xml::escape::escape;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod body;
mod built_in;
mod storage;

pub use body::{body, has_files, one, page, refresh, with_names};
pub(super) use body::{to_adf, to_storage};
pub use storage::Unreadable;
use storage::What;

/// How many keys go in one question of `ask_words`. That many were tried.
pub const KEYS_AT_ONCE: usize = 500;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub about: String,
    /// They go on the page that is made from it.
    pub labels: Vec<String>,
    pub from: From,
    /// What to ask, in the order of the text.
    pub variables: Vec<Variable>,
    /// The text, in the storage format of Confluence.
    pub storage: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum From {
    /// The id of its space.
    Space(String),
    Site,
    /// It comes with Confluence.
    Blueprint,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Line,
    Lines,
    Choice(Vec<String>),
}

/// What an answer of Confluence with templates has.
#[derive(Debug, PartialEq)]
pub struct Listed {
    pub templates: Vec<Template>,
    /// How many couldn't be read. Those aren't gone, so what is kept of them stays.
    pub unreadable: usize,
}

/// Reads an answer of `template/page` or `template/blueprint` with `expand=body`. `None` when it isn't one.
/// Leaves out what only a blueprint can fill, such as the page with a list of all meeting notes.
pub fn read(json: &Value) -> Option<Listed> {
    let mut listed = Listed {
        templates: Vec::new(),
        unreadable: 0,
    };
    for one in json["results"].as_array()? {
        match template(one) {
            Some(Some(template)) => listed.templates.push(template),
            Some(None) => {}
            None => listed.unreadable += 1,
        }
    }
    Some(listed)
}

/// `None` when it can't be read, `Some(None)` when nobody can start from it.
pub(super) fn template(json: &Value) -> Option<Option<Template>> {
    let text = |value: &Value| value.as_str().map(str::to_string);
    let storage = text(&json["body"]["storage"]["value"])?;
    let parts = storage::parts(&storage).ok()?;
    if built_in::only_for_blueprint(&parts) {
        return Some(None);
    }
    let from = match (json["templateType"].as_str()?, &json["space"]["id"]) {
        ("blueprint", _) => From::Blueprint,
        (_, Value::Number(id)) => From::Space(id.to_string()),
        (_, Value::String(id)) => From::Space(id.clone()),
        _ => From::Site,
    };
    let labels = json["labels"].as_array().into_iter().flatten();
    let mut name = text(&json["name"])?;
    let mut about = text(&json["description"]).unwrap_or_default();
    // Confluence has a few names and many descriptions that are only a key, and has no words for those either.
    // Someone's own can look like one, such as `Node.js`.
    if from == From::Blueprint {
        name = built_in::words(&name);
        if built_in::is_key(&about) {
            about.clear();
        }
    }
    Some(Some(Template {
        id: text(&json["templateId"])?,
        name,
        about,
        labels: labels.filter_map(|label| text(&label["name"])).collect(),
        from,
        variables: variables(&parts),
        storage,
    }))
}

/// The variables that are in the text, each once. The first declaration of a name counts.
fn variables(parts: &storage::Parts) -> Vec<Variable> {
    let mut all: Vec<Variable> = Vec::new();
    for piece in &parts.pieces {
        if let What::Variable { name, raw } = &piece.what
            && !(*raw && built_in::is_known(name))
            && all.iter().all(|variable| variable.name != *name)
        {
            let declared = parts
                .declared
                .iter()
                .find(|variable| variable.name == *name);
            all.push(declared.cloned().unwrap_or(Variable {
                name: name.clone(),
                kind: Kind::Line,
            }));
        }
    }
    all
}

/// The keys in a template for which Confluence has the words, each once.
pub fn keys(template: &Template) -> Result<Vec<String>, Unreadable> {
    let mut keys = Vec::new();
    for piece in storage::parts(&template.storage)?.pieces {
        if let What::Words { key, .. } = piece.what
            && !keys.contains(&key)
        {
            keys.push(key);
        }
    }
    Ok(keys)
}

/// A text in storage format that asks Confluence for the words of these keys, by converting it to ADF.
pub fn ask_words(keys: &[String]) -> String {
    let mut text = String::new();
    for key in keys {
        let _ = write!(text, r#"<p><at:i18n at:key="{}"/></p>"#, escape(key));
    }
    text
}

/// The words from the ADF that came back, by key. A key without words isn't in it. `None` when it is no answer to
/// this question.
pub fn heard(keys: &[String], adf: &Value) -> Option<HashMap<String, String>> {
    let blocks = adf["content"].as_array()?;
    if blocks.len() != keys.len() {
        return None;
    }
    let words = blocks.iter().map(|block| {
        let texts = block["content"].as_array().into_iter().flatten();
        texts
            .filter_map(|node| node["text"].as_str())
            .collect::<String>()
    });
    // For a key that it doesn't know, Confluence gives the key.
    let known = keys.iter().zip(words).filter(|(key, words)| *key != words);
    Some(known.map(|(key, words)| (key.clone(), words)).collect())
}

/// What goes into a template.
pub struct Filling<'a> {
    /// By the name of the variable. Without one, a choice gets its first option and the rest stays empty.
    pub answers: &'a HashMap<String, String>,
    /// What `heard` gave. For a key that isn't in it, the last part of the key is used.
    pub words: &'a HashMap<String, String>,
    pub today: NaiveDate,
    /// The account id of who makes the page.
    pub me: &'a str,
}

/// The text of the page, in storage format, with nothing left of the template itself.
pub fn fill(template: &Template, filling: &Filling) -> Result<String, Unreadable> {
    let parts = storage::parts(&template.storage)?;
    let mut text = String::with_capacity(template.storage.len());
    let mut from = 0;
    for piece in parts.pieces {
        text.push_str(&template.storage[from..piece.at.start]);
        from = piece.at.end;
        match piece.what {
            What::Nothing => {}
            What::Emoji(emoji) => text.push_str(&escape(&*emoji)),
            What::Variable { name, raw } => match built_in::value(&name, filling).filter(|_| raw) {
                Some(value) => text.push_str(&value),
                None => {
                    let asked = template
                        .variables
                        .iter()
                        .find(|variable| variable.name == name);
                    let answer = match (filling.answers.get(&name), asked.map(|asked| &asked.kind))
                    {
                        (Some(answer), _) => answer.as_str(),
                        (None, Some(Kind::Choice(options))) => {
                            options.first().map_or("", String::as_str)
                        }
                        (None, _) => "",
                    };
                    let several = matches!(
                        asked,
                        Some(Variable {
                            kind: Kind::Lines,
                            ..
                        })
                    );
                    text.push_str(&answered(answer, several && !piece.plain));
                }
            },
            What::Words { key, raw } => match filling.words.get(&key) {
                Some(words) if raw && !piece.plain && storage::is_whole(words) => {
                    text.push_str(words)
                }
                Some(words) if raw => text.push_str(&escape(storage::without_tags(words))),
                Some(words) => text.push_str(&escape(words.as_str())),
                None => text.push_str(&escape(built_in::words(&key))),
            },
        }
    }
    text.push_str(&template.storage[from..]);
    Ok(text)
}

/// An answer as text in storage format. One character that XML doesn't allow would spoil the whole page.
fn answered(answer: &str, several: bool) -> String {
    escape(allowed(answer)).replace('\n', if several { "<br/>" } else { " " })
}

/// Without what XML doesn't allow, and with one kind of line end.
fn allowed(answer: &str) -> String {
    let answer = answer.replace("\r\n", "\n").replace('\r', "\n");
    let allowed = |c: &char| {
        matches!(c, '\n' | '\t') || !(c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
    };
    answer.trim_end().chars().filter(allowed).collect()
}

/// The title that a template button gives a new page. Confluence writes the date like this in every language.
pub fn title(pattern: &str, today: NaiveDate, space_name: &str, space_key: &str) -> String {
    let today = today.format("%Y-%m-%d").to_string();
    let known = [
        ("@currentDate", today.as_str()),
        ("@spaceName", space_name),
        ("@spaceKey", space_key),
    ];
    let mut title = String::new();
    let mut rest = pattern;
    // In one go, so that a name with `@spaceKey` in it stays as it is.
    while let Some(at) = rest.find('@') {
        title.push_str(&rest[..at]);
        rest = &rest[at..];
        let (word, value) = known
            .into_iter()
            .find(|(word, _)| rest.starts_with(word))
            .unwrap_or(("@", "@"));
        title.push_str(value);
        rest = &rest[word.len()..];
    }
    title + rest
}

#[cfg(test)]
mod tests;
