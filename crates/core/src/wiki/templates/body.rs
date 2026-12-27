//! From a template to the text of a page.
//!
//! Confluence converts a template once, with a word of our own in the place of each answer. That
//! text is kept, and the answers go in here. So the second time it needs no connection, whatever
//! the answers are.

use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use serde_json::{Value, json};

use super::{
    Filling, From, KEYS_AT_ONCE, Kind, Template, Unreadable, allowed, ask_words, fill, heard, keys,
};
use crate::{
    adf,
    edits::is_new,
    wiki::{
        Asked, WikiAsk,
        calls::{
            V1,
            templates::{self as calls, ListOf, all},
        },
        macros::{NoResult, PATIENCE, Reach, convert},
    },
};

/// The place of an answer is this word, its number, and [`END`]. Letters and digits only, so that
/// Confluence takes it everywhere: in an address, a setting of a macro and an instruction.
const START: &str = "JirstAnswer";
const END: &str = "Here";
/// In the place of today. Nobody has it in a template.
const DAY: NaiveDate = NaiveDate::from_ymd_opt(1971, 3, 4).expect("a real day");
/// What Confluence gives with 200 for a text that it can't read.
const CORRUPTED: &str = "Corrupted content - please contact Atlassian Support";

fn unexpected(what: &str) -> NoResult {
    NoResult::Asked(Asked::Unexpected(what.into()))
}

impl std::convert::From<Unreadable> for NoResult {
    fn from(why: Unreadable) -> NoResult {
        unexpected(&why.to_string())
    }
}

/// Storage format to ADF. It takes one to two seconds.
pub(in crate::wiki) fn to_adf(ask: &WikiAsk, storage: &str) -> Result<Value, NoResult> {
    let to = format!("{V1}/contentbody/convert/async/atlas_doc_format");
    let body = json!({"representation": "storage", "value": storage});
    let doc = convert(ask, &to, &body, PATIENCE)?;
    if doc.contains(CORRUPTED) && !storage.contains(CORRUPTED) {
        return Err(unexpected("a text that Confluence can't read"));
    }
    let doc: Value = serde_json::from_str(&doc).map_err(|_| unexpected("a text that isn't ADF"))?;
    match adf::kind(&doc) {
        "doc" => Ok(doc),
        _ => Err(unexpected("a text that isn't ADF")),
    }
}

pub(in crate::wiki) fn to_storage(ask: &WikiAsk, doc: &Value) -> Result<String, NoResult> {
    let to = format!("{V1}/contentbody/convert/async/storage");
    let body = json!({"representation": "atlas_doc_format", "value": doc.to_string()});
    convert(ask, &to, &body, PATIENCE)
}

/// Asks for the lists of templates and keeps each one that comes. One that fails doesn't stop the
/// others. `space` is its id and key.
pub fn refresh(
    ask: &WikiAsk,
    space: Option<(u64, &str)>,
    copy: &mut impl Reach,
    now: DateTime<Utc>,
) -> Result<(), NoResult> {
    let space = space.filter(|(id, _)| !is_new(*id));
    let space = space.map(|(id, key)| (From::Space(id.to_string()), ListOf::Space(key)));
    let others = [
        (From::Site, ListOf::Site),
        (From::Blueprint, ListOf::Blueprints),
    ];
    let mut done = Ok(());
    for (from, of) in space.into_iter().chain(others) {
        let one = match ask.ask(|client| all(client, of)) {
            Ok(listed) => copy.with(|store| store.set_templates(&from, &listed, now)),
            Err(why) => Err(why.into()),
        };
        done = done.and(one);
    }
    done
}

/// One by its id, also of another space or made just now. From the copy when Confluence can't be
/// asked.
pub fn one(ask: &WikiAsk, id: &str, copy: &mut impl Reach) -> Result<Template, NoResult> {
    match ask.ask(|client| calls::one(client, id)) {
        Ok(there) => {
            copy.with(|store| store.put_template(&there))?;
            Ok(there)
        }
        Err(Asked::Gone) => {
            copy.with(|store| store.drop_template(id))?;
            Err(Asked::Gone.into())
        }
        Err(why) => copy.with(|store| store.template(id))?.ok_or(why.into()),
    }
}

/// The text of a page with places for the answers, for [`page`]. From the copy when it was made
/// before, and otherwise Confluence makes it.
pub fn body(ask: &WikiAsk, template: &Template, copy: &mut impl Reach) -> Result<Value, NoResult> {
    if let Some(kept) = copy.with(|store| store.template_body(template))? {
        return Ok(kept);
    }
    let mut words = HashMap::new();
    for keys in keys(template)?.chunks(KEYS_AT_ONCE) {
        let answer = to_adf(ask, &ask_words(keys))?;
        let some = heard(keys, &answer).ok_or_else(|| unexpected("words for a template"))?;
        words.extend(some);
    }
    let names = template.variables.iter().enumerate();
    let places = names.map(|(at, it)| (it.name.clone(), format!("{START}{at}{END}")));
    let storage = fill(
        template,
        &Filling {
            answers: &places.collect(),
            words: &words,
            today: DAY,
            me: ask.account_id(),
        },
    )?;
    let doc = match storage.trim().is_empty() {
        true => json!({"type": "doc", "version": 1, "content": []}),
        false => to_adf(ask, &storage)?,
    };
    copy.with(|store| store.keep_template_body(template, &doc))?;
    Ok(doc)
}

/// The text of the page. `answers` are by the name of the variable. Without one, a choice gets its
/// first option and the rest stays empty.
pub fn page(
    body: &Value,
    template: &Template,
    answers: &HashMap<String, String>,
    today: NaiveDate,
) -> Value {
    let all = template.variables.iter().map(|it| {
        let first = match &it.kind {
            Kind::Choice(options) => options.first().map_or("", String::as_str),
            _ => "",
        };
        let answer = answers.get(&it.name).map_or(first, String::as_str);
        let answer = allowed(answer);
        match it.kind {
            Kind::Lines => answer,
            _ => answer.replace('\n', " "),
        }
    });
    let mut doc = body.clone();
    put_in(&mut doc, &all.collect::<Vec<_>>(), &day(today), false);
    doc
}

/// For a look at the template: the name of each variable is in its place.
pub fn with_names(body: &Value, template: &Template, today: NaiveDate) -> Value {
    let names = template.variables.iter();
    let names: Vec<String> = names.map(|it| format!("[{}]", it.name)).collect();
    let mut doc = body.clone();
    put_in(&mut doc, &names, &day(today), false);
    doc
}

/// As in the attributes of a date.
fn day(day: NaiveDate) -> String {
    let start = day.and_time(NaiveTime::MIN).and_utc();
    start.timestamp_millis().to_string()
}

fn put_in(node: &mut Value, answers: &[String], today: &str, is_code: bool) {
    let is_code = is_code || adf::kind(node) == "codeBlock";
    if adf::kind(node) == "date" && node["attrs"]["timestamp"] == day(DAY) {
        node["attrs"]["timestamp"] = today.into();
        return;
    }
    match node {
        // In a setting and an instruction there is room for one line.
        Value::String(text) => {
            if let Some(new) = answered(text, answers) {
                *text = new.replace('\n', " ");
            }
        }
        Value::Array(all) => {
            let old = std::mem::take(all);
            all.extend(old.into_iter().flat_map(|mut one| {
                let text = one["text"].as_str().filter(|_| adf::kind(&one) == "text");
                let new = text.and_then(|it| answered(it, answers));
                put_in(&mut one, answers, today, is_code);
                match new {
                    Some(new) => lines(&one, &new, is_code),
                    None => vec![one],
                }
            }));
        }
        Value::Object(fields) => {
            for value in fields.values_mut() {
                put_in(value, answers, today, is_code);
            }
        }
        _ => {}
    }
}

/// `node` with this text. ADF has no line ends in a text and no empty ones.
fn lines(node: &Value, text: &str, is_code: bool) -> Vec<Value> {
    let with = |text: &str| {
        let mut node = node.clone();
        node["text"] = text.into();
        node
    };
    if is_code {
        return (!text.is_empty()).then(|| with(text)).into_iter().collect();
    }
    let mut all = Vec::new();
    for (at, line) in text.split('\n').enumerate() {
        if at > 0 {
            all.push(json!({"type": "hardBreak"}));
        }
        if !line.is_empty() {
            all.push(with(line));
        }
    }
    all
}

/// In one go, so that an answer that looks like a place stays as it is. `None` without a place.
fn answered(text: &str, answers: &[String]) -> Option<String> {
    let mut done = String::new();
    let (mut rest, mut found) = (text, false);
    while let Some(at) = rest.find(START) {
        let after = &rest[at + START.len()..];
        let place = after.find(END).and_then(|end| {
            let answer = answers.get(after[..end].parse::<usize>().ok()?)?;
            Some((answer, &after[end + END.len()..]))
        });
        done.push_str(&rest[..at]);
        match place {
            Some((answer, after)) => {
                done.push_str(answer);
                (rest, found) = (after, true);
            }
            None => {
                done.push_str(START);
                rest = after;
            }
        }
    }
    found.then(|| done + rest)
}

/// Confluence can't have pictures and files in a template, except a picture of another site.
pub fn has_files(doc: &Value) -> bool {
    let is_file =
        matches!(adf::kind(doc), "media" | "mediaInline") && doc["attrs"]["type"] != "external";
    is_file || adf::content(doc).iter().any(has_files)
}
