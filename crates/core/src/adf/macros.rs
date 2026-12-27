//! Macros of Confluence and add-ons of Jira: something that an app works out in the text.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{Block, Look, blocks, content, kind, look, string};

/// The parameter that has the text of a macro whose text has no blocks, such as `html`.
const PLAIN: &str = "__bodyContent";
/// The app that draws a table as a chart.
const CHART: &str = "com.atlassian.chart";

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Macro {
    /// The app it is from. Confluence's own have `com.atlassian.confluence.macro.core`.
    pub app: String,
    /// Which macro of that app, such as `toc`.
    pub key: String,
    /// Its name in the language of whoever saved the text last.
    pub title: Option<String>,
    pub params: Params,
    /// The blocks in it. Several for one with tabs, and none for one that has no text.
    pub bodies: Vec<Vec<Block>>,
    /// Its text, when that has no blocks.
    pub plain: Option<String>,
    /// Confluence gives one when it saves the text.
    pub id: Option<String>,
    pub look: Look,
}

/// What someone chose for a macro.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Params {
    /// By name. The empty name is that of a parameter without one.
    pub text: BTreeMap<String, String>,
    /// All of it as it is in the document.
    pub raw: Value,
}

impl Params {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.text.get(name).map(String::as_str)
    }
}

impl Macro {
    /// From the attributes alone, so without what is in it.
    pub(crate) fn of(attrs: &Value) -> Macro {
        Macro::read(&serde_json::json!({"attrs": attrs}))
    }

    pub(crate) fn is_chart(&self) -> bool {
        self.app == CHART
    }

    pub(super) fn read(node: &Value) -> Macro {
        let attrs = &node["attrs"];
        let raw = &attrs["parameters"];
        let about = &raw["macroMetadata"];
        let all = raw["macroParams"].as_object().into_iter().flatten();
        let mut text: BTreeMap<_, _> = all
            .filter_map(|(name, it)| {
                let value = match &it["value"] {
                    Value::String(value) => value.clone(),
                    value @ (Value::Number(_) | Value::Bool(_)) => value.to_string(),
                    _ => return None,
                };
                Some((name.clone(), value))
            })
            .collect();
        let bodies = match kind(node) {
            "bodiedExtension" => vec![blocks(node)],
            "multiBodiedExtension" => content(node).iter().map(blocks).collect(),
            _ => Vec::new(),
        };
        Macro {
            app: string(&attrs["extensionType"]).unwrap_or_default(),
            key: string(&attrs["extensionKey"]).unwrap_or_default(),
            title: string(&about["title"]),
            plain: text.remove(PLAIN),
            params: Params {
                text,
                raw: raw.clone(),
            },
            bodies,
            id: string(&about["macroId"]["value"]).or_else(|| string(&attrs["localId"])),
            look: look(node),
        }
    }

    /// Its name, when it is a place to go to with `#`.
    pub fn anchor(&self) -> Option<&str> {
        self.params.get("").filter(|_| self.key == "anchor")
    }

    pub(super) fn block(self) -> Block {
        match self.is_chart() {
            true => Block::Chart(self),
            false => Block::Macro(self),
        }
    }
}

/// The text of a macro whose text has no blocks.
pub(super) fn plain(node: &Value) -> Option<&str> {
    node["attrs"]["parameters"]["macroParams"][PLAIN]["value"].as_str()
}
