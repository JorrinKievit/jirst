//! Pieces of text to start from: a few that come with Jirst, and the ones that someone saved.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    adf::from_pasted,
    store::{Store, StoreError},
};

/// Where someone's own templates are kept.
const OWN: &str = "app.templates";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Template {
    pub name: String,
    pub document: Value,
}

/// The ones that come with Jirst.
pub fn built_in() -> Vec<Template> {
    let all = [
        (
            "Decision (DACI)",
            "| Role | Who |\n| --- | --- |\n| Driver | |\n| Approver | |\n| Contributors | |\n\
             | Informed | |\n\n## Background\n\nWhy do we have to decide this, and by when?\n\n\
             ## Options\n\n| Option | For | Against |\n| --- | --- | --- |\n| 1 | | |\n| 2 | | |\n\n\
             ## Decision\n\nWhat did we choose, and why?",
        ),
        (
            "Status update",
            "## Summary\n\nHow is it going, in one or two sentences?\n\n## Done\n\n- What is ready\n\n\
             ## Next\n\n- What comes now\n\n## Risks and questions\n\n- What could go wrong",
        ),
        (
            "Meeting notes",
            "**Who:** \n\n## Goals\n\n- What we want to know or decide\n\n## Notes\n\n\
             - What was said\n\n## Decisions\n\n- What we agreed\n\n## Action items\n\n\
             - [ ] Who does what, and by when",
        ),
        (
            "Bug report",
            "## What happens\n\nWhat did you see?\n\n## What should happen\n\nWhat did you expect?\n\n\
             ## Steps to repeat it\n\n1. First step\n2. Second step\n\n## Where\n\n\
             | | |\n| --- | --- |\n| Version | |\n| System or browser | |",
        ),
        (
            "Release steps",
            "## Before\n\n- [ ] Everything in this version is done\n- [ ] The tests pass\n\
             - [ ] The release notes are written\n\n## Release\n\n- [ ] Put it live\n\
             - [ ] Check that it works\n\n## After\n\n- [ ] Tell everyone\n\n\
             ## If it goes wrong\n\nHow do we go back?",
        ),
    ];
    let template = |(name, text): (&str, &str)| Template {
        name: name.into(),
        document: json!({"type": "doc", "version": 1, "content": from_pasted(text)}),
    };
    all.map(template).into()
}

impl Store {
    /// Someone's own templates, in the order they were saved.
    pub fn templates(&self) -> Result<Vec<Template>, StoreError> {
        match self.setting(OWN)? {
            Some(all) => serde_json::from_str(&all).map_err(|_| StoreError::Damaged),
            None => Ok(Vec::new()),
        }
    }

    pub fn set_templates(&mut self, all: &[Template]) -> Result<(), StoreError> {
        let all = serde_json::to_string(all).map_err(|_| StoreError::Damaged)?;
        self.set_setting(OWN, &all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{adf, editor::Editor, store::DbKey};

    #[test]
    fn templates_are_valid() {
        for Template { name, document } in built_in() {
            let now = Editor::new(Some(&document)).document().unwrap();
            assert!(adf::same(&document, &now), "{name}");
            // What Markdown doesn't know would still be there as signs.
            let words = adf::plain(&document);
            for sign in ["#", "|", "**", "[ ]", "---"] {
                assert!(!words.contains(sign), "{name}: {words}");
            }
        }
    }

    #[test]
    fn own_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        assert_eq!(store.templates().unwrap(), []);
        store.set_templates(&built_in()[..2]).unwrap();
        assert_eq!(store.templates().unwrap(), built_in()[..2]);
        store.set_setting(OWN, "{").unwrap();
        assert!(store.templates().is_err());
    }
}
