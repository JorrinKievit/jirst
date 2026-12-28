//! Which tables the file has. A feature has its steps in its own file, and they are known by name,
//! so that two features that are built at the same time never fight over a number.

use std::collections::HashSet;

use rusqlite::{Connection, Transaction};

use super::{
    batch, comments, content, databases, drafts, edits, files, links, macros, new, notices, parts,
    people, progress, settings, spaces, tasks, templates, tree_edits,
};
use crate::store::{
    EVERY_COMMIT, StoreError, begin, empty_the_log, keep_a_log, keep_old, with_old_kept,
};

/// The tables of one feature, and what happens to them.
#[derive(Clone, Copy)]
pub(super) struct Feature {
    /// Name and SQL. A step never changes after it landed: add another one. It may use the tables
    /// of the features above its own in [`FEATURES`].
    ///
    /// Never drop what is in `mine`, also not when a step makes everything else new.
    pub steps: &'static [(&'static str, &'static str)],
    /// Run when content leaves the copy. `?1` has the ids as a JSON list. A table that points to
    /// content has a line here. It stores the id and takes the title from `content`.
    pub forget: &'static [&'static str],
    /// The same for spaces, for what belongs to a space and isn't content.
    pub forget_spaces: &'static [&'static str],
    /// Table and condition: the rows that only this computer has. "Copy again" keeps these and
    /// empties every other table.
    pub mine: &'static [(&'static str, &'static str)],
}

pub(super) const FEATURES: &[Feature] = &[
    settings::FEATURE,
    people::FEATURE,
    spaces::FEATURE,
    notices::FEATURE,
    content::FEATURE,
    comments::FEATURE,
    files::FEATURE,
    drafts::FEATURE,
    progress::FEATURE,
    links::FEATURE,
    parts::FEATURE,
    tasks::FEATURE,
    macros::FEATURE,
    databases::FEATURE,
    edits::FEATURE,
    batch::FEATURE,
    new::FEATURE,
    tree_edits::FEATURE,
    templates::FEATURE,
];

/// Runs the steps that this file doesn't have yet.
pub(super) fn update(db: &mut Connection, features: &[Feature]) -> Result<(), StoreError> {
    with_old_kept(|has_room| update_once(db, features, has_room))
}

fn update_once(
    db: &mut Connection,
    features: &[Feature],
    has_room: bool,
) -> Result<(), StoreError> {
    // The first read is what tells whether the key fits.
    let done = steps_done(db)?;
    let steps = || features.iter().flat_map(|it| it.steps);
    let known: HashSet<&str> = steps().map(|(name, _)| *name).collect();
    if done.iter().any(|name| !known.contains(&**name)) {
        return Err(StoreError::NewerLayout);
    }
    keep_a_log(db)?;
    db.execute_batch(EVERY_COMMIT)?;
    if done.len() == known.len() {
        return Ok(());
    }
    // A new file has nothing to keep, and others can be opening it right now.
    if !done.is_empty() {
        empty_the_log(db);
    }
    let change = begin(db)?;
    change.execute_batch("CREATE TABLE IF NOT EXISTS layout (name TEXT PRIMARY KEY)")?;
    // Read again, because another connection can have done it in the meantime.
    let done = steps_done(&change)?;
    if !done.is_empty() && done.len() < known.len() {
        keep_old(&change, has_room);
    }
    for (name, sql) in steps().filter(|(name, _)| !done.contains(*name)) {
        change.execute_batch(sql)?;
        change.execute("INSERT INTO layout VALUES (?1)", [name])?;
    }
    Ok(change.commit()?)
}

fn steps_done(db: &Connection) -> Result<HashSet<String>, StoreError> {
    let sql = "SELECT 1 FROM sqlite_master WHERE name = 'layout'";
    if !db.prepare(sql)?.exists([])? {
        return Ok(HashSet::new());
    }
    let mut names = db.prepare("SELECT name FROM layout")?;
    let names = names.query_map([], |row| row.get(0))?;
    Ok(names.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn forget(change: &Transaction, ids: &[u64]) -> Result<(), StoreError> {
    run(change, FEATURES.iter().flat_map(|it| it.forget), ids)
}

pub(super) fn forget_spaces(change: &Transaction, ids: &[u64]) -> Result<(), StoreError> {
    forget(change, &content::in_spaces(change, ids)?)?;
    run(change, FEATURES.iter().flat_map(|it| it.forget_spaces), ids)
}

fn run<'a>(
    change: &Transaction,
    all: impl Iterator<Item = &'a &'static str>,
    ids: &[u64],
) -> Result<(), StoreError> {
    if ids.is_empty() {
        return Ok(());
    }
    let ids = super::to_json(&ids)?;
    for sql in all {
        let mut sql = change.prepare_cached(sql)?;
        // One that empties a whole table has no use for the ids.
        match sql.parameter_count() {
            0 => sql.execute([])?,
            _ => sql.execute([&ids])?,
        };
    }
    Ok(())
}

/// Empties every table, except for what only this computer has.
pub(super) fn empty(change: &Transaction) -> Result<(), StoreError> {
    // A shadow table is the inside of a virtual one, such as the index of the words.
    let sql = "SELECT name FROM pragma_table_list WHERE schema = 'main'
                   AND type IN ('table', 'virtual') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
                   AND name <> 'layout'";
    let mut tables = change.prepare(sql)?;
    let tables = tables.query_map([], |row| row.get::<_, String>(0))?;
    let tables: Vec<String> = tables.collect::<rusqlite::Result<_>>()?;
    let mine = || FEATURES.iter().flat_map(|it| it.mine);
    for table in tables {
        let kept: Vec<String> = mine()
            .filter(|(name, _)| *name == table)
            .map(|(_, rows)| format!("NOT ({rows})"))
            .collect();
        let gone = match kept.is_empty() {
            true => "1".into(),
            false => kept.join(" AND "),
        };
        change.execute(&format!("DELETE FROM \"{table}\" WHERE {gone}"), [])?;
    }
    Ok(())
}
