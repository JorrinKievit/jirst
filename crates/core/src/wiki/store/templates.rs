//! Templates of Confluence, with the text that each one becomes, and the changes to them that
//! aren't in Confluence yet.

use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use super::{Store, drafts::Unsent, layout::Feature, pack, read_space, time, unpack};
use crate::{
    store::StoreError,
    wiki::{
        edits::templates::TemplateDraft,
        templates::{From, Listed, Template},
    },
};

pub(super) const FEATURE: Feature = Feature {
    steps: &[(
        "templates",
        // `body` is the text of a page with places for the answers, as Confluence made it of `doc`.
        "CREATE TABLE template (id TEXT PRIMARY KEY, place TEXT NOT NULL, doc BLOB NOT NULL,
            body BLOB) WITHOUT ROWID;
        CREATE INDEX template_place ON template (place);
        CREATE TABLE template_list (place TEXT PRIMARY KEY, at INTEGER NOT NULL) WITHOUT ROWID;
        CREATE TABLE template_star (id TEXT PRIMARY KEY) WITHOUT ROWID;
        CREATE TABLE template_draft (id INTEGER PRIMARY KEY AUTOINCREMENT, data BLOB NOT NULL);",
    )],
    forget: &[],
    forget_spaces: &[
        "DELETE FROM template WHERE place IN (SELECT 'space:' || value FROM json_each(?1))",
        "DELETE FROM template_list WHERE place IN (SELECT 'space:' || value FROM json_each(?1))",
    ],
    mine: &[("template_star", "1"), ("template_draft", "1")],
};

fn place(from: &From) -> String {
    match from {
        From::Space(id) => format!("space:{id}"),
        From::Site => "site".into(),
        From::Blueprint => "blueprint".into(),
    }
}

/// What the copy has of the templates for one space.
#[derive(Default)]
pub struct KeptTemplates {
    pub all: Vec<Template>,
    /// Some never came, or can't be read. So nobody can say that there are no others.
    pub is_partial: bool,
}

impl Store {
    /// Those of this space, of the site, and those that come with Confluence.
    pub fn templates(&self, space: Option<u64>) -> Result<KeptTemplates, StoreError> {
        let mut kept = KeptTemplates::default();
        let space = space.map(|id| From::Space(id.to_string()));
        for from in space.iter().chain([&From::Site, &From::Blueprint]) {
            let place = place(from);
            let sql = "SELECT 1 FROM template_list WHERE place = ?1";
            kept.is_partial |= !self.db.prepare_cached(sql)?.exists([&place])?;
            let sql = "SELECT doc FROM template WHERE place = ?1";
            let mut query = self.db.prepare_cached(sql)?;
            let rows = query.query_map([&place], |row| row.get::<_, Vec<u8>>(0))?;
            for doc in rows {
                match unpack(&doc?) {
                    Ok(template) => kept.all.push(template),
                    // Confluence can give it again.
                    Err(_) => kept.is_partial = true,
                }
            }
        }
        Ok(kept)
    }

    pub fn template(&self, id: &str) -> Result<Option<Template>, StoreError> {
        let sql = "SELECT doc FROM template WHERE id = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let doc: Option<Vec<u8>> = query.query_row([id], |row| row.get(0)).optional()?;
        Ok(doc.and_then(|it| unpack(&it).ok()))
    }

    /// Takes in a whole list. Those that aren't in it go, unless Jirst couldn't read some of it.
    /// Nothing is stored of a space that isn't in the copy any more: this person can have lost it
    /// while the answer was on its way.
    pub fn set_templates(
        &mut self,
        from: &From,
        listed: &Listed,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let change = self.change()?;
        if !is_here(&change, from)? {
            return Ok(());
        }
        let place = place(from);
        if listed.unreadable == 0 {
            let ids: HashSet<&str> = listed.templates.iter().map(|it| &*it.id).collect();
            let ids = super::to_json(&ids)?;
            change.execute(
                "DELETE FROM template WHERE place = ?1
                     AND id NOT IN (SELECT value FROM json_each(?2))",
                [&place, &ids],
            )?;
        }
        for template in &listed.templates {
            put(&change, &place, template)?;
        }
        change.execute(
            "INSERT OR REPLACE INTO template_list VALUES (?1, ?2)",
            params![place, time(now)],
        )?;
        Ok(change.commit()?)
    }

    pub(crate) fn put_template(&mut self, template: &Template) -> Result<(), StoreError> {
        let change = self.change()?;
        if is_here(&change, &template.from)? {
            put(&change, &place(&template.from), template)?;
        }
        Ok(change.commit()?)
    }

    pub(crate) fn drop_template(&mut self, id: &str) -> Result<(), StoreError> {
        self.db
            .execute("DELETE FROM template WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The text that Confluence made of this template, as long as the template is still the same.
    pub(crate) fn template_body(&self, template: &Template) -> Result<Option<Value>, StoreError> {
        let sql = "SELECT doc, body FROM template WHERE id = ?1 AND body IS NOT NULL";
        let mut query = self.db.prepare_cached(sql)?;
        let row = query.query_row([&template.id], |row| Ok((row.get(0)?, row.get(1)?)));
        let row: Option<(Vec<u8>, Vec<u8>)> = row.optional()?;
        let Some((doc, body)) = row else {
            return Ok(None);
        };
        let is_same = unpack::<Template>(&doc).is_ok_and(|it| it.storage == template.storage);
        Ok(is_same.then(|| unpack(&body).ok()).flatten())
    }

    pub(crate) fn keep_template_body(
        &mut self,
        template: &Template,
        body: &Value,
    ) -> Result<(), StoreError> {
        // Another one came in meanwhile.
        if self.template(&template.id)?.map(|it| it.storage) != Some(template.storage.clone()) {
            return Ok(());
        }
        let sql = "UPDATE template SET body = ?2 WHERE id = ?1";
        self.db.execute(sql, params![template.id, pack(body)?])?;
        Ok(())
    }

    /// The ids of those with a star. Confluence doesn't share its own, so these are of this computer.
    pub fn starred_templates(&self) -> Result<HashSet<String>, StoreError> {
        let mut query = self.db.prepare_cached("SELECT id FROM template_star")?;
        let ids = query.query_map([], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    pub fn star_template(&mut self, id: &str, on: bool) -> Result<(), StoreError> {
        let sql = match on {
            true => "INSERT OR IGNORE INTO template_star VALUES (?1)",
            false => "DELETE FROM template_star WHERE id = ?1",
        };
        self.db.execute(sql, [id])?;
        Ok(())
    }

    /// Templates that this person writes and that aren't in Confluence, or not like this. One that is
    /// damaged may not hide the others.
    pub fn template_drafts(&self) -> Result<Vec<(i64, TemplateDraft)>, StoreError> {
        let all = self.every_template_draft()?.into_iter();
        Ok(all.filter_map(|(id, it)| Some((id, it?))).collect())
    }

    /// `None` for one that can't be read.
    fn every_template_draft(&self) -> Result<Vec<(i64, Option<TemplateDraft>)>, StoreError> {
        let sql = "SELECT id, data FROM template_draft ORDER BY id";
        let mut query = self.db.prepare_cached(sql)?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get::<_, Vec<u8>>(1)?)))?;
        rows.map(|row| {
            let (id, data) = row?;
            Ok((id, unpack(&data).ok()))
        })
        .collect()
    }

    /// What signing out loses of them.
    pub(super) fn unsent_templates(&self) -> Result<Vec<Unsent>, StoreError> {
        let all = self.every_template_draft()?.into_iter();
        let all = all.filter(|(_, it)| it.as_ref().is_none_or(TemplateDraft::is_changed));
        all.map(|(id, it)| {
            let mut words = DefaultHasher::new();
            let says = it.map(|it| it.says);
            if let Some(says) = &says {
                super::to_json(says)?.hash(&mut words);
            }
            let title = match says.as_ref().map(|it| it.name.trim()) {
                None => "a template that Jirst can't read",
                Some("") => "a new template",
                Some(name) => name,
            };
            Ok(Unsent {
                content: 0,
                title: Some(title.into()),
                what: format!("template {id} {:x}", words.finish()),
            })
        })
        .collect()
    }

    pub fn template_draft(&self, id: i64) -> Result<Option<TemplateDraft>, StoreError> {
        let sql = "SELECT data FROM template_draft WHERE id = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let data: Option<Vec<u8>> = query.query_row([id], |row| row.get(0)).optional()?;
        data.map(|it| unpack(&it)).transpose()
    }

    pub fn add_template_draft(&mut self, draft: &TemplateDraft) -> Result<i64, StoreError> {
        let sql = "INSERT INTO template_draft (data) VALUES (?1)";
        self.db.execute(sql, [pack(draft)?])?;
        Ok(self.db.last_insert_rowid())
    }

    /// Puts one back under its own id, with what someone typed after it was sent.
    pub fn put_template_draft(&mut self, id: i64, draft: &TemplateDraft) -> Result<(), StoreError> {
        let sql = "INSERT OR REPLACE INTO template_draft (id, data) VALUES (?1, ?2)";
        self.db.execute(sql, params![id, pack(draft)?])?;
        Ok(())
    }

    /// Changes one in one go, so that what is typed and what is sent never undo each other. `None`
    /// when it is gone.
    pub fn change_template_draft<T>(
        &mut self,
        id: i64,
        act: impl FnOnce(&mut TemplateDraft) -> T,
    ) -> Result<Option<T>, StoreError> {
        let change = self.change()?;
        let sql = "SELECT data FROM template_draft WHERE id = ?1";
        let data = change.query_row(sql, [id], |row| row.get::<_, Vec<u8>>(0));
        let Some(data) = data.optional()? else {
            return Ok(None);
        };
        let mut draft = unpack(&data)?;
        let done = act(&mut draft);
        let sql = "UPDATE template_draft SET data = ?2 WHERE id = ?1";
        change.execute(sql, params![id, pack(&draft)?])?;
        change.commit()?;
        Ok(Some(done))
    }

    pub fn drop_template_draft(&mut self, id: i64) -> Result<(), StoreError> {
        self.db
            .execute("DELETE FROM template_draft WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn is_here(change: &rusqlite::Transaction, from: &From) -> Result<bool, StoreError> {
    match from {
        From::Space(id) => match id.parse() {
            Ok(id) => Ok(read_space(change, id)?.is_some()),
            Err(_) => Ok(false),
        },
        _ => Ok(true),
    }
}

fn put(change: &rusqlite::Transaction, place: &str, template: &Template) -> Result<(), StoreError> {
    let sql = "SELECT doc FROM template WHERE id = ?1";
    let mut old = change.prepare_cached(sql)?;
    let old: Option<Vec<u8>> = old.query_row([&template.id], |row| row.get(0)).optional()?;
    let old = old.and_then(|it| unpack::<Template>(&it).ok());
    let keeps_body = old.is_some_and(|it| it.storage == template.storage);
    let sql = "INSERT INTO template (id, place, doc) VALUES (?1, ?2, ?3)
               ON CONFLICT (id) DO UPDATE SET place = ?2, doc = ?3,
                   body = CASE WHEN ?4 THEN body END";
    change.prepare_cached(sql)?.execute(params![
        template.id,
        place,
        pack(template)?,
        keeps_body
    ])?;
    Ok(())
}
