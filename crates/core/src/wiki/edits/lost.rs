//! Whether a version of the site is the one that a request without an answer made.

use serde_json::{Value, json};

use crate::{
    adf::{
        content, kind,
        same::{is_text, join, normal},
    },
    wiki::Text,
};

/// What tells two nodes of the same kind apart: which person, file, work item, macro or day.
const ABOUT: [&str; 7] = [
    "id",
    "url",
    "extensionKey",
    "resourceId",
    "timestamp",
    "text",
    "state",
];

/// Whether `made` has the title, the blocks and the words of `sent`. Marks and other attributes may
/// differ, because Confluence drops those. One with less in it isn't it: that can come from this
/// person in the browser, while the request never arrived.
pub(in crate::wiki) fn is_made_of(sent: &Text, made: &Text) -> bool {
    sent.title == made.title && bones(&normal(&sent.doc)) == bones(&normal(&made.doc))
}

fn bones(node: &Value) -> Value {
    if is_text(node) {
        return json!({"type": "text", "text": node["text"]});
    }
    let mut out = json!({"type": kind(node)});
    for name in ABOUT {
        if let Some(value) = node["attrs"].get(name) {
            out[name] = value.clone();
        }
    }
    let inner = join(content(node).iter().map(bones));
    if !inner.is_empty() {
        out["content"] = inner.into();
    }
    out
}
