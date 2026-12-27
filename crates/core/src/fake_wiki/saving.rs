//! What Confluence makes of a text when it is saved, as in `recorded/saving.json`.

use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use serde_json::{Value, json};

use super::{State, person};

/// By node or mark, its attributes. From the schema that the tests of the editor have.
static KNOWN: LazyLock<HashMap<String, HashSet<String>>> = LazyLock::new(|| {
    let schema = include_str!("../editor/tests/adf-schema.json");
    let schema: Value = serde_json::from_str(schema).unwrap();
    let mut known: HashMap<String, HashSet<String>> = HashMap::new();
    for one in schema["definitions"].as_object().unwrap().values() {
        for shape in shapes(&schema, one) {
            let Some(name) = shape["properties"]["type"]["enum"][0].as_str() else {
                continue;
            };
            let names = known.entry(name.into()).or_default();
            for attrs in shapes(&schema, &shape["properties"]["attrs"]) {
                names.extend(attrs["properties"].as_object().unwrap().keys().cloned());
            }
        }
    }
    // Only Confluence has these.
    for name in ["multiBodiedExtension", "extensionFrame"] {
        known.insert(name.into(), known["bodiedExtension"].clone());
    }
    known
});

/// Everything in a definition that has properties.
fn shapes<'a>(schema: &'a Value, one: &'a Value) -> Vec<&'a Value> {
    if let Some(name) = one["$ref"].as_str() {
        let name = name.rsplit('/').next().unwrap();
        return shapes(schema, &schema["definitions"][name]);
    }
    let lists = ["allOf", "anyOf"].iter();
    let inner = lists.flat_map(|name| one[name].as_array().into_iter().flatten());
    let mut all: Vec<_> = inner.flat_map(|it| shapes(schema, it)).collect();
    if one["properties"].is_object() {
        all.push(one);
    }
    all
}

/// `None` when it has a node that Confluence doesn't know.
pub(super) fn save(state: &State, mut doc: Value) -> Option<Value> {
    node(state, &mut doc).then_some(doc)
}

fn node(state: &State, one: &mut Value) -> bool {
    let kind = one["type"].as_str().unwrap_or_default().to_string();
    let Some(known) = KNOWN.get(&kind) else {
        return false;
    };
    keep(one, known);
    marks(one, kind == "text");
    match &*kind {
        "status" => {
            default(one, "style", json!("bold"));
            default(one, "localId", json!("made-up"));
        }
        "mention" => {
            let who = one["attrs"]["id"].as_str().unwrap_or_default();
            if state.is_person(who) {
                one["attrs"]["text"] = json!(format!("@{}", person(who).1));
            }
        }
        "table" => table(one),
        "layoutColumn" => fraction(one, "width"),
        "extension" | "bodiedExtension" | "inlineExtension" | "multiBodiedExtension" => {
            // Also when it came from an app.
            one["attrs"]["extensionType"] = json!("com.atlassian.confluence.macro.core");
            let key = one["attrs"]["extensionKey"].clone();
            let how = &mut one["attrs"]["parameters"];
            if how["macroMetadata"]["macroId"].is_null() {
                how["macroMetadata"]["macroId"] = json!({"value": "made-up"});
            }
            how["macroMetadata"]["schemaVersion"] = json!({"value": "1"});
            how["macroMetadata"]["title"] = key;
            if kind == "inlineExtension" {
                how["macroParams"]["legacyAnchorId"] = json!({"value": "made-up"});
                how["macroParams"]["_parentId"] = json!({"value": "made-up"});
            }
        }
        "mediaSingle" => media(state, one),
        _ => {}
    }
    let inner = one.get_mut("content").and_then(Value::as_array_mut);
    let mut inner = inner.into_iter().flatten();
    inner.all(|it| node(state, it))
}

/// Drops the attributes that it doesn't know.
fn keep(one: &mut Value, known: &HashSet<String>) {
    let Some(attrs) = one.get_mut("attrs").and_then(Value::as_object_mut) else {
        return;
    };
    attrs.retain(|name, _| known.contains(name) || name.starts_with("__"));
    if attrs.is_empty() {
        one.as_object_mut().unwrap().remove("attrs");
    }
}

/// A size stays on a paragraph, and not on words. The order turns round with every save, so sending
/// words with two marks back as they came makes a version.
fn marks(one: &mut Value, is_text: bool) {
    let Some(marks) = one.get_mut("marks").and_then(Value::as_array_mut) else {
        return;
    };
    let kind = |mark: &Value| mark["type"].as_str().unwrap_or_default().to_string();
    marks.retain(|mark| KNOWN.contains_key(&kind(mark)) && !(is_text && kind(mark) == "fontSize"));
    marks
        .iter_mut()
        .for_each(|mark| keep(mark, &KNOWN[&kind(mark)]));
    marks.reverse();
    if marks.is_empty() {
        one.as_object_mut().unwrap().remove("marks");
    }
}

fn default(one: &mut Value, name: &str, value: Value) {
    if one["attrs"][name].is_null() {
        one["attrs"][name] = value;
    }
}

/// Whole numbers come back as fractions.
fn fraction(one: &mut Value, name: &str) {
    if let Some(number) = one["attrs"][name].as_f64() {
        one["attrs"][name] = json!(number);
    }
}

/// Only the widths in the first row count, and they move up to the left when one is missing.
fn table(one: &mut Value) {
    default(one, "layout", json!("default"));
    if one["attrs"]["width"].is_number() {
        fraction(one, "width");
    }
    let attrs = one["attrs"].as_object_mut().unwrap();
    attrs.retain(|name, value| name != "isNumberColumnEnabled" || *value == true);
    let rows = one["content"].as_array_mut().into_iter().flatten();
    let mut widths = None;
    // By column, how many more rows a cell from above takes.
    let mut taken: Vec<u64> = Vec::new();
    for row in rows {
        let cells = row["content"].as_array_mut().unwrap();
        let given = |cell: &Value| {
            cell["attrs"]["colwidth"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        };
        let widths = widths.get_or_insert_with(|| cells.iter().flat_map(given).collect::<Vec<_>>());
        let mut column = 0;
        for cell in cells {
            default(cell, "colspan", json!(1));
            default(cell, "rowspan", json!(1));
            while taken.get(column).is_some_and(|it| *it > 0) {
                column += 1;
            }
            let span = cell["attrs"]["colspan"].as_u64().unwrap() as usize;
            let width = |at| widths.get(at).and_then(Value::as_f64).unwrap_or(0.0);
            let own: Vec<f64> = (column..column + span).map(width).collect();
            taken.resize(taken.len().max(column + span), 0);
            let rows = cell["attrs"]["rowspan"].as_u64().unwrap();
            taken[column..column + span].fill(rows);
            column += span;
            match widths.is_empty() {
                true => drop(cell["attrs"].as_object_mut().unwrap().remove("colwidth")),
                false => cell["attrs"]["colwidth"] = json!(own),
            }
        }
        taken.iter_mut().for_each(|it| *it = it.saturating_sub(1));
    }
}

impl State {
    /// How the files in a text are now.
    pub(super) fn files_now(&self, value: &mut Value) {
        match value {
            Value::Array(all) => all.iter_mut().for_each(|it| self.files_now(it)),
            Value::Object(all) => all.values_mut().for_each(|it| self.files_now(it)),
            _ => return,
        }
        if value["type"] != "media" {
            return;
        }
        let Some(name) = value["attrs"]["__fileName"].as_str().map(String::from) else {
            return;
        };
        let id = value["attrs"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let mut all = self.files.values();
        let Some(file) = all.find(|it| it.is(&id)) else {
            return;
        };
        let attrs = value["attrs"].as_object_mut().unwrap();
        if !file.shows_as(&name) {
            attrs.remove("__fileName");
            attrs.remove("__fileSize");
            attrs.insert("id".into(), json!("UNKNOWN_MEDIA_ID"));
            attrs.insert("collection".into(), json!(""));
            return;
        }
        attrs.insert("id".into(), json!(file.last().media));
        attrs.insert("__fileSize".into(), json!(file.last().bytes.len()));
        attrs.insert(
            "collection".into(),
            json!(format!("contentId-{}", file.page)),
        );
    }
}

/// A picture gets its size. Another file becomes a link to it.
fn media(state: &State, one: &mut Value) {
    let media = &mut one["content"][0];
    let id = media["attrs"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let Some(file) = state.files.values().find(|it| it.is(&id)) else {
        return;
    };
    let attrs = media["attrs"].as_object_mut().unwrap();
    attrs.insert("id".into(), json!(file.last().media));
    attrs.insert("__fileSize".into(), json!(file.last().bytes.len()));
    attrs.insert("__fileMimeType".into(), json!(file.kind()));
    attrs.insert("__fileName".into(), json!(file.name));
    if file.kind().starts_with("image/") {
        if let Ok(size) = imagesize::blob_size(&file.last().bytes)
            && attrs.get("width").is_none()
        {
            attrs.insert("width".into(), json!(size.width));
            attrs.insert("height".into(), json!(size.height));
        }
        let width = media["attrs"]["width"].clone();
        default(one, "width", width);
        default(one, "widthType", json!("pixel"));
        return;
    }
    attrs.remove("width");
    attrs.remove("height");
    *one = json!({"type": "mediaGroup", "content": one["content"]});
}
