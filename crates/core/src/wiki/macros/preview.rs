//! The part of a page that a list shows next to its title.

use serde_json::{Value, json};

use super::Around;
use crate::{
    adf::{self, Block, Inline, Marks},
    store::StoreError,
    wiki::links::{link_to, make_whole},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Preview {
    None,
    /// Only what is in an excerpt macro, for a page that has one.
    Excerpt,
    /// The excerpt, or otherwise the top of the page.
    Top,
    /// The top of the page, also when it has an excerpt.
    Start,
    Whole,
}

/// How much of the top of a page shows, in letters. A block that starts before this shows whole.
const TOP: usize = 300;

pub(super) fn text(words: &str) -> Inline {
    Inline::Text {
        text: words.into(),
        marks: Marks::default(),
    }
}

/// `None` when Jirst doesn't have the text yet.
pub(super) fn preview(
    page: u64,
    show: Preview,
    around: &Around,
) -> Result<Option<Vec<Block>>, StoreError> {
    if show == Preview::None {
        return Ok(Some(Vec::new()));
    }
    let Some(text) = around.store.text(page)? else {
        return Ok(None);
    };
    let excerpt = || excerpt(&text.doc).map(without_macros);
    let doc = match show {
        Preview::None => None,
        Preview::Excerpt => excerpt(),
        Preview::Top => excerpt().or_else(|| Some(top(without_macros(&text.doc)))),
        Preview::Start => Some(top(without_macros(&text.doc))),
        Preview::Whole => Some(without_macros(&text.doc)),
    };
    let Some(mut doc) = doc else {
        return Ok(Some(Vec::new()));
    };
    // Its links are about that page, and this is another one.
    let site = around.all()?;
    let content = site.get(page);
    let key = content.and_then(|it| site.space(it.space));
    let address = content
        .zip(key)
        .and_then(|(it, space)| link_to(around.site, &space.key, it, None, None));
    if let Some(address) = address {
        make_whole(&mut doc, &address, around.site);
    }
    Ok(Some(adf::read(&doc)))
}

/// The first excerpt macro in a text.
fn excerpt(node: &Value) -> Option<&Value> {
    let is_excerpt = adf::kind(node) == "bodiedExtension"
        && node["attrs"]["extensionKey"] == "excerpt"
        && node["attrs"]["extensionType"] == super::CORE;
    match is_excerpt {
        true => Some(node),
        false => adf::content(node).iter().find_map(excerpt),
    }
}

/// The text with the bodies of macros in their place, and without the others. A list in a list
/// could otherwise show itself without an end.
pub(in crate::wiki) fn without_macros(node: &Value) -> Value {
    fn add(node: &Value, out: &mut Vec<Value>) {
        match adf::kind(node) {
            "extension" | "inlineExtension" => {}
            "bodiedExtension" => adf::content(node).iter().for_each(|it| add(it, out)),
            // One with tabs has a part around each body.
            "multiBodiedExtension" => {
                let bodies = adf::content(node).iter().flat_map(adf::content);
                bodies.for_each(|it| add(it, out));
            }
            _ => out.push(inside(node)),
        }
    }
    fn inside(node: &Value) -> Value {
        let Some(node) = node.as_object() else {
            return node.clone();
        };
        let mut new = serde_json::Map::new();
        for (name, value) in node {
            let value = match value.as_array().filter(|_| name == "content") {
                Some(content) => {
                    let mut all = Vec::new();
                    content.iter().for_each(|it| add(it, &mut all));
                    Value::Array(all)
                }
                None => value.clone(),
            };
            new.insert(name.clone(), value);
        }
        Value::Object(new)
    }
    let mut doc = json!({"type": "doc", "version": 1});
    doc["content"] = inside(node)["content"].take();
    doc
}

/// The top of a text as words on one line, for a list.
pub(crate) fn start_of(doc: &Value) -> String {
    let doc = top(without_macros(doc));
    let blocks = adf::content(&doc).iter().map(adf::plain);
    let words = blocks.collect::<Vec<_>>().join(" ");
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(TOP).collect()
}

fn top(mut doc: Value) -> Value {
    let mut letters = 0;
    if let Some(content) = doc["content"].as_array_mut() {
        let used = content.iter().take_while(|node| {
            let shows = letters < TOP;
            letters += adf::plain(node).chars().count();
            shows
        });
        let used = used.count();
        content.truncate(used);
    }
    doc
}
