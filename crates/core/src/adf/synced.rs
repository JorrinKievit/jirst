//! Synced blocks: a text in one description, the source, that others show a copy of.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::{content, kind};
use crate::{
    edits::{new_ids, with_edits},
    model::WorkItem,
    store::{Store, StoreError, work_item_in_jira},
};

/// Jira's name for the block with the content.
pub(crate) const SOURCE: &str = "bodiedSyncBlock";
/// The attribute that a source has in common with its copies.
pub(crate) const ID: &str = "resourceId";

fn id(node: &Value) -> Option<&str> {
    let is_source = kind(node) == SOURCE;
    let id = node["attrs"][ID].as_str().filter(|_| is_source)?;
    (!id.is_empty()).then_some(id)
}

fn add_ids<'a>(node: &'a Value, out: &mut Vec<&'a str>) {
    out.extend(id(node));
    content(node).iter().for_each(|child| add_ids(child, out));
}

/// The source with this id.
pub(crate) fn find<'a>(node: &'a Value, wanted: &str) -> Option<&'a Value> {
    if id(node) == Some(wanted) {
        return Some(node);
    }
    content(node).iter().find_map(|child| find(child, wanted))
}

/// The ids of the sources in it.
pub(crate) fn sources(nodes: &Value) -> HashSet<String> {
    let mut ids = Vec::new();
    let nodes = nodes.as_array().into_iter().flatten();
    nodes.for_each(|node| add_ids(node, &mut ids));
    ids.into_iter().map(String::from).collect()
}

/// Puts the content of each source in its place, when `f` says so for its id. Tells whether there
/// was one.
pub(crate) fn without_sources(nodes: &mut Value, f: &mut dyn FnMut(&str) -> bool) -> bool {
    let Some(all) = nodes.as_array_mut() else {
        return false;
    };
    let mut found = false;
    let mut out = Vec::new();
    for mut node in std::mem::take(all) {
        if let Some(inside) = node.get_mut("content") {
            found |= without_sources(inside, f);
        }
        if kind(&node) == SOURCE && f(node["attrs"][ID].as_str().unwrap_or_default()) {
            found = true;
            match content(&node) {
                // What it is in can't be empty.
                [] => out.push(json!({"type": "paragraph"})),
                inside => out.extend_from_slice(inside),
            }
            continue;
        }
        out.push(node);
    }
    *all = out;
    found
}

/// Remembers which sources a work item with its pending edits has. They go together with its words.
pub(crate) fn save(change: &Transaction, item: &WorkItem) -> Result<(), StoreError> {
    let sql = "DELETE FROM synced WHERE item = ?1";
    change.prepare_cached(sql)?.execute([item.id as i64])?;
    let mut ids = Vec::new();
    add_ids(&item.fields["description"], &mut ids);
    let sql = "INSERT OR IGNORE INTO synced (id, item) VALUES (?1, ?2)";
    for id in ids {
        let values = params![id, item.id as i64];
        change.prepare_cached(sql)?.execute(values)?;
    }
    Ok(())
}

/// For a copy from before this was remembered.
pub(crate) fn fill(change: &Transaction) -> Result<(), StoreError> {
    let sql = "SELECT facts.id FROM facts JOIN work_item ON work_item.id = facts.id
               WHERE instr(fields, ?1)
                  OR EXISTS (SELECT 1 FROM edit WHERE item = facts.id AND instr(change, ?1))";
    let mut query = change.prepare(sql)?;
    let ids = query.query_map([SOURCE], |row| row.get::<_, i64>(0))?;
    let ids = ids.collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        let item = work_item_in_jira(change, id as u64)
            .and_then(|item| item.map(|item| with_edits(change, item)).transpose());
        match item {
            Ok(Some(item)) => save(change, &item)?,
            // Sync brings it back when it changes.
            Ok(None) | Err(StoreError::Damaged) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

impl Store {
    /// The content of the source with this id as a document, and the work item that has it. Also
    /// when the source's id is what comes after the last `/`. A clone has the same source, and then
    /// the oldest work item counts. Its pictures belong to that work item, so their names take
    /// their place.
    pub fn synced_block(&self, id: &str) -> Result<Option<(u64, Value)>, StoreError> {
        let last = id.rsplit('/').next().unwrap_or_default();
        for id in [id, last] {
            let sql = "SELECT item FROM synced WHERE id = ?1 ORDER BY item LIMIT 1";
            let mut query = self.db.prepare_cached(sql)?;
            let item = query.query_row([id], |row| Ok(row.get::<_, i64>(0)? as u64));
            let Some(item) = item.optional()? else {
                continue;
            };
            let key = self.key_of(item)?.unwrap_or_default();
            let found = self.work_item(&key)?;
            let source = found.as_ref();
            let source = source.and_then(|it| find(&it.fields["description"], id));
            return Ok(source.map(|source| {
                let mut inside = Value::from(content(source));
                new_ids(&mut inside, &mut |_, _| None);
                (
                    item,
                    json!({"type": "doc", "version": 1, "content": inside}),
                )
            }));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        adf::{Block, plain, read},
        store::DbKey,
    };

    fn text(words: &str) -> Value {
        json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
    }

    fn source(id: &str, content: Value) -> Value {
        json!({"type": SOURCE, "attrs": {ID: id, "localId": "l"}, "content": content})
    }

    fn copy(id: &str) -> Value {
        json!({"type": "syncBlock", "attrs": {ID: id, "localId": "l"}})
    }

    fn doc(content: Value) -> Value {
        json!({"type": "doc", "version": 1, "content": content})
    }

    fn item(id: u64, minute: u32, content: Value) -> WorkItem {
        WorkItem {
            id,
            key: format!("AB-{id}"),
            space_key: "AB".into(),
            updated: format!("2026-12-01T10:{minute:02}:00Z").parse().unwrap(),
            fields: json!({"summary": "x", "description": doc(content)}),
        }
    }

    fn with(items: &[WorkItem]) -> (tempfile::TempDir, DbKey, Store) {
        let dir = tempfile::tempdir().unwrap();
        let key = DbKey::random().unwrap();
        let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        store.save_work_items(items).unwrap();
        (dir, key, store)
    }

    /// The work item and the words of a source.
    fn found(store: &Store, id: &str) -> Option<(u64, String)> {
        let found = store.synced_block(id).unwrap();
        found.map(|(item, document)| (item, plain(&document)))
    }

    #[test]
    fn source_shows_its_content() {
        let list = json!({"type": "bulletList", "content": [
            {"type": "listItem", "content": [text("Ladder")]},
        ]});
        let inside = json!([text("Bring:"), {"type": "panel", "content": [list]}]);
        let blocks = read(&doc(json!([source("s", inside.clone()), copy("s")])));
        let expected = Block::Synced {
            id: "s".into(),
            blocks: Some(read(&doc(inside.clone()))),
        };
        assert!(blocks[0] == expected);
        let expected = Block::Synced {
            id: "s".into(),
            blocks: None,
        };
        assert!(blocks[1] == expected);
        let (_dir, _, store) = with(&[item(1, 0, json!([source("s", inside)]))]);
        let index = crate::facts::Index::load(&store).unwrap();
        let hits = crate::search::find("ladder", &index, &store, 5).unwrap();
        assert_eq!(hits.iter().map(|hit| hit.id).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn copy_finds_its_source() {
        let nested = json!({"type": "layoutSection", "content": [
            {"type": "layoutColumn", "content": [source("s", json!([text("Here")]))]},
        ]});
        let (_dir, _, store) = with(&[item(1, 0, json!([text("a"), nested]))]);
        let here = Some((1, "Here".to_string()));
        assert_eq!(found(&store, "s"), here);
        assert_eq!(found(&store, "x/10234/s"), here);
        assert_eq!(found(&store, "s/x"), None);
        assert_eq!(found(&store, "other"), None);
    }

    #[test]
    fn found_after_a_change() {
        let at = |id, minute, words| item(id, minute, json!([source("s", json!([text(words)]))]));
        let (_dir, _, mut store) = with(&[at(1, 0, "Old"), at(2, 0, "Clone")]);
        assert_eq!(found(&store, "s"), Some((1, "Old".into())));
        store.save_work_items(&[at(1, 1, "New")]).unwrap();
        assert_eq!(found(&store, "s"), Some((1, "New".into())));
        // Without the clone nothing changes, and without the first one the clone takes over.
        store.remove_work_items(&[2]).unwrap();
        assert_eq!(found(&store, "s"), Some((1, "New".into())));
        store.save_work_items(&[at(2, 2, "Clone")]).unwrap();
        store.save_work_items(&[item(1, 3, json!([]))]).unwrap();
        assert_eq!(found(&store, "s"), Some((2, "Clone".into())));
        store.remove_work_items(&[2]).unwrap();
        assert_eq!(found(&store, "s"), None);
    }

    #[test]
    fn blocks_in_a_circle() {
        let (_dir, _, store) = with(&[
            item(1, 0, json!([source("a", json!([copy("b")]))])),
            item(2, 0, json!([source("b", json!([copy("a")]))])),
        ]);
        let (item, document) = store.synced_block("a").unwrap().unwrap();
        assert_eq!(item, 1);
        // Reading never looks up another one.
        let expected = Block::Synced {
            id: "b".into(),
            blocks: None,
        };
        assert!(read(&document) == [expected]);
        for nothing in ["", "/", "q"] {
            assert_eq!(found(&store, nothing), None);
        }
        let nameless = json!([source("", json!([text("x")]))]);
        let (_dir, _, store) = with(&[self::item(1, 0, nameless)]);
        assert_eq!(found(&store, ""), None);
    }

    #[test]
    fn pictures_become_names() {
        let picture = json!({"type": "mediaSingle", "content": [
            {"type": "media", "attrs": {"type": "file", "id": "m", "alt": "roof.png"}},
        ]});
        let (_dir, _, store) = with(&[item(1, 0, json!([source("s", json!([picture]))]))]);
        assert_eq!(found(&store, "s"), Some((1, "roof.png".into())));
    }

    #[test]
    fn copy_with_layout_20() {
        let (dir, key, store) = with(&[item(1, 0, json!([source("s", json!([text("Here")]))]))]);
        let old = "DROP TRIGGER synced_deleted; DROP TABLE synced;
                   DROP TABLE waiting_change; ALTER TABLE notice_state DROP COLUMN has_new_text;
                   PRAGMA user_version = 20;";
        store.db.execute_batch(old).unwrap();
        drop(store);
        let store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
        assert_eq!(found(&store, "s"), Some((1, "Here".into())));
    }
}
