//! Whether two texts are equal, apart from what Jira and Confluence change by themselves.
//!
//! Every change in here was seen on the test site. They are in the table "What changes in a text"
//! of `.agents/skills/atlassian-api/confluence.md`. What gets lost isn't one of them.

use serde_json::{Map, Value, json};

use super::{PIXELS_PER_PERCENT, content, kind};

/// Whether two documents or nodes are equal, apart from what Jira and Confluence change by
/// themselves.
pub fn same(a: &Value, b: &Value) -> bool {
    normal(a) == normal(b)
}

/// The place of the first real difference, such as `/content/3/attrs/width`. `None` when they are
/// the [`same`]. Texts next to each other with the same marks count as one there.
pub fn difference(a: &Value, b: &Value) -> Option<String> {
    let mut place = String::new();
    differs(&normal(a), &normal(b), &mut place).then_some(place)
}

/// Adds where they differ to `place`. What a node is comes before what is in it.
fn differs(a: &Value, b: &Value, place: &mut String) -> bool {
    if a == b {
        return false;
    }
    let step = match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let names = a.keys().chain(b.keys()).map(String::as_str);
            let names = names.filter(|name| !["type", "content"].contains(name));
            let mut names = ["type"].into_iter().chain(names).chain(["content"]);
            let name = names.find(|name| a.get(*name) != b.get(*name));
            name.map(|name| (a.get(name), b.get(name), name.to_string()))
        }
        (Value::Array(a), Value::Array(b)) => {
            let at = a.iter().zip(b).position(|(a, b)| a != b);
            let at = at.unwrap_or(a.len().min(b.len()));
            Some((a.get(at), b.get(at), at.to_string()))
        }
        _ => None,
    };
    if let Some((a, b, name)) = step {
        place.push('/');
        place.push_str(&name);
        if let (Some(a), Some(b)) = (a, b) {
            differs(a, b, place);
        }
    }
    true
}

/// A node as it would be after saving, without what is only there after saving.
pub(crate) fn normal(node: &Value) -> Value {
    let Some(fields) = node.as_object() else {
        return node.clone();
    };
    let mut out = Map::new();
    for (name, value) in fields {
        let value = match (&**name, value) {
            ("attrs", Value::Object(attrs)) => normal_attrs(kind(node), attrs).into(),
            ("marks", Value::Array(marks)) => {
                let mut marks: Vec<_> = marks.iter().map(normal).collect();
                marks.sort_by_cached_key(Value::to_string);
                marks.dedup();
                marks.into()
            }
            ("content", Value::Array(content)) => join(content.iter().map(normal)).into(),
            _ => value.clone(),
        };
        out.insert(name.clone(), value);
    }
    match kind(node) {
        "paragraph" => {
            if let Some(alone) = macro_alone(&out) {
                return alone;
            }
        }
        "table" => widths_of_first_row(&mut out),
        "mediaSingle" => size_in_pixels(&mut out),
        _ => {}
    }
    out.retain(|_, value| !is_empty(value));
    out.into()
}

fn normal_attrs(kind: &str, attrs: &Map<String, Value>) -> Map<String, Value> {
    /// Ids, and what is remembered about a person, a link or a file.
    const ADDED: [&str; 6] = [
        "localId",
        "accessLevel",
        "__confluenceMetadata",
        "__fileName",
        "__fileSize",
        "__fileMimeType",
    ];
    let attrs = attrs.iter();
    let attrs = attrs.filter(|(name, _)| !ADDED.contains(&&***name));
    let mut attrs: Map<_, _> = attrs
        .map(|(name, value)| (name.clone(), whole_numbers(value)))
        .collect();
    /// What it is when it isn't there.
    fn leave_out(attrs: &mut Map<String, Value>, name: &str, usual: Value) {
        if attrs.get(name) == Some(&usual) {
            attrs.remove(name);
        }
    }
    match kind {
        // The person's real name comes in. A line break can only have one text.
        "mention" | "hardBreak" => drop(attrs.remove("text")),
        // Its name says which one it is.
        "emoji" => drop(attrs.remove("id")),
        "orderedList" => leave_out(&mut attrs, "order", json!(1)),
        "status" => leave_out(&mut attrs, "style", json!("bold")),
        "date" => {
            if let Some(date) = super::date(&attrs) {
                attrs.insert("timestamp".into(), json!(date.to_string()));
            }
        }
        "table" => {
            leave_out(&mut attrs, "layout", json!("default"));
            leave_out(&mut attrs, "isNumberColumnEnabled", json!(false));
        }
        "tableCell" | "tableHeader" => {
            leave_out(&mut attrs, "colspan", json!(1));
            leave_out(&mut attrs, "rowspan", json!(1));
            let widths = attrs.get("colwidth").and_then(Value::as_array);
            if widths.is_some_and(|all| all.iter().all(|width| *width == json!(0))) {
                attrs.remove("colwidth");
            }
        }
        "mediaInline" => leave_out(&mut attrs, "type", json!("file")),
        "media" if attrs.get("type") == Some(&json!("file")) => {
            if !attrs.contains_key("width") && !attrs.contains_key("height") {
                attrs.insert("width".into(), json!(224));
                attrs.insert("height".into(), json!(320));
            }
        }
        "extension" | "inlineExtension" | "bodiedExtension" | "multiBodiedExtension" => {
            leave_out(&mut attrs, "layout", json!("default"));
            let is_widget = attrs.get("extensionKey") == Some(&json!("widget"));
            if let Some(all) = attrs.get_mut("parameters").and_then(Value::as_object_mut) {
                // Its id, its title in someone's language and its version.
                all.remove("macroMetadata");
                // What it draws, such as the card of a person. It comes in after publishing.
                all.remove("macroOutput");
                if let Some(all) = all.get_mut("macroParams").and_then(Value::as_object_mut) {
                    all.remove("_parentId");
                    all.remove("legacyAnchorId");
                    all.remove("_referencedContentId");
                    normal_params(is_widget, all);
                }
                all.retain(|_, value| !is_empty(value));
            }
        }
        _ => {}
    }
    for name in ["color", "panelColor"] {
        if let Some(Value::String(colour)) = attrs.get_mut(name)
            && colour.starts_with('#')
        {
            colour.make_ascii_uppercase();
        }
    }
    for name in ["href", "url"] {
        if let Some(Value::String(url)) = attrs.get_mut(name)
            && let Some(short) = without_title(url)
        {
            *url = short;
        }
    }
    attrs.retain(|_, value| !is_empty(value));
    attrs
}

/// An anchor, a content tree and a live search come back in a paragraph of their own.
fn macro_alone(paragraph: &Map<String, Value>) -> Option<Value> {
    let [one] = paragraph.get("content")?.as_array()?.as_slice() else {
        return None;
    };
    let has_look = paragraph.get("attrs").is_some_and(|it| !is_empty(it))
        || paragraph.get("marks").is_some_and(|it| !is_empty(it));
    if kind(one) != "inlineExtension" || has_look {
        return None;
    }
    let mut one = one.clone();
    one["type"] = json!("extension");
    Some(one)
}

/// What Confluence writes in the parameters by itself.
fn normal_params(is_widget: bool, all: &mut Map<String, Value>) {
    if let Some(Value::String(cql)) = all.get_mut("cql").and_then(|it| it.get_mut("value")) {
        // It puts spaces between everything that isn't in quotes.
        let parts = cql.split('"').enumerate();
        let parts = parts.map(|(at, part)| match at % 2 {
            0 => part.split_whitespace().collect(),
            _ => part.to_string(),
        });
        *cql = parts.collect::<Vec<String>>().join("\"");
    }
    if is_widget {
        // How it shows the address, and the size.
        all.remove("overlay");
        all.remove("_template");
        for (name, usual) in [("width", "400"), ("height", "300")] {
            let size = all.get(name).and_then(|it| it["value"].as_str());
            let size = size.map(|it| it.trim_end_matches("px").to_string());
            match size {
                Some(size) if size == usual => _ = all.remove(name),
                Some(size) => all[name]["value"] = size.into(),
                None => {}
            }
        }
    }
}

/// Whole numbers come back as fractions.
fn whole_numbers(value: &Value) -> Value {
    match value {
        Value::Number(number) => match number.as_f64() {
            // Above this a fraction can't tell two whole numbers apart.
            Some(it) if it.fract() == 0. && it.abs() < 9e15 => json!(it as i64),
            _ => value.clone(),
        },
        Value::Array(all) => all.iter().map(whole_numbers).collect(),
        Value::Object(all) => {
            let all = all.iter();
            all.map(|(name, value)| (name.clone(), whole_numbers(value)))
                .collect()
        }
        _ => value.clone(),
    }
}

/// The address of a page, blog post or space in Confluence, without the title behind it that can
/// go or come. `None` for every other address.
fn without_title(url: &str) -> Option<String> {
    let (site, rest) = url.split_once("/wiki/spaces/")?;
    let (path, behind) = rest.split_at(rest.find(['?', '#']).unwrap_or(rest.len()));
    let parts: Vec<_> = path.split('/').collect();
    let is_id = |id: &str| !id.is_empty() && id.bytes().all(|it| it.is_ascii_digit());
    let known = match parts[..] {
        [_, "pages", id, _] if is_id(id) => 3,
        [_, "blog", _, _, _, id, _] if is_id(id) => 6,
        [_, "overview"] => 1,
        _ => return None,
    };
    let path = parts[..known].join("/");
    Some(format!("{site}/wiki/spaces/{path}{behind}"))
}

/// The first row says how wide the columns are. Once it does, every other row gets those widths.
fn widths_of_first_row(table: &mut Map<String, Value>) {
    let Some(rows) = table.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    let has_width = |cell: &Value| !cell["attrs"]["colwidth"].is_null();
    let Some((first, rest)) = rows.split_first_mut() else {
        return;
    };
    if !content(first).iter().any(has_width) {
        return;
    }
    for row in rest {
        let cells = row.get_mut("content").and_then(Value::as_array_mut);
        for cell in cells.into_iter().flatten() {
            let Some(attrs) = cell.get_mut("attrs").and_then(Value::as_object_mut) else {
                continue;
            };
            attrs.remove("colwidth");
            if attrs.is_empty() {
                cell.as_object_mut().map(|cell| cell.remove("attrs"));
            }
        }
    }
}

/// A picture gets a place and a width in pixels, also when it had none or a percentage.
fn size_in_pixels(single: &mut Map<String, Value>) {
    // A map panics on a name that it doesn't have, and a value doesn't.
    let own = single
        .get("content")
        .map(|it| it[0]["attrs"]["width"].clone());
    let own = own.unwrap_or_default();
    let attrs = single.entry("attrs").or_insert_with(|| json!({}));
    let Some(attrs) = attrs.as_object_mut() else {
        return;
    };
    let layout = attrs.entry("layout").or_insert(json!("align-start"));
    let layout = layout.as_str().unwrap_or_default().to_string();
    let width = match (&*layout, attrs.get("width").and_then(Value::as_f64)) {
        (_, Some(_)) if attrs.get("widthType") == Some(&json!("pixel")) => return,
        (_, Some(percent)) => json!((percent * PIXELS_PER_PERCENT).floor() as i64),
        ("wide", None) => json!(680),
        ("full-width", None) => json!(960),
        _ if own.is_null() => return,
        _ => own,
    };
    attrs.insert("width".into(), width);
    attrs.insert("widthType".into(), json!("pixel"));
}

/// Puts texts with the same marks that follow each other together.
pub(crate) fn join(nodes: impl IntoIterator<Item = Value>) -> Vec<Value> {
    let mut joined: Vec<Value> = Vec::new();
    for node in nodes {
        match joined.last_mut() {
            Some(last) if is_text(last) && is_text(&node) && last["marks"] == node["marks"] => {
                let both = [&*last, &node].map(|it| it["text"].as_str().unwrap_or_default());
                last["text"] = both.concat().into();
            }
            _ => joined.push(node),
        }
    }
    joined
}

pub(crate) fn is_text(node: &Value) -> bool {
    kind(node) == "text" && node["text"].is_string()
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}
