//! Changes to the gadgets of a dashboard that Jira doesn't have yet. Each one shows at once, so they
//! are stored: they go on after a restart, in the order in which someone made them.

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::{ChangeError, SiteChange};
use crate::{
    dashboards::{GadgetColour, Setup},
    forms::{from_json, to_json},
    store::{Store, StoreError},
};

#[derive(Clone, PartialEq)]
pub struct Waiting {
    pub id: i64,
    pub dashboard: String,
    /// What it does, such as "Move Pie chart".
    pub title: String,
    pub change: SiteChange,
    pub copy: Option<Copied>,
    pub made: DateTime<Utc>,
}

impl Waiting {
    /// Whether this one goes too when `first` doesn't happen. A move after another change of the
    /// places started from a dashboard that never was.
    pub fn goes_with(&self, first: &Waiting) -> bool {
        let is_place = !matches!(
            first.change,
            SiteChange::EditGadget { .. } | SiteChange::SetUpGadget { .. }
        );
        is_place
            && self.id > first.id
            && self.dashboard == first.dashboard
            && matches!(self.change, SiteChange::MoveGadget { .. })
    }
}

/// What a new gadget gets from the one that it is a copy of.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Copied {
    pub setup: Option<Setup>,
    pub title: String,
    pub colour: GadgetColour,
}

/// A new gadget that maybe arrived.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Tried {
    pub at: DateTime<Utc>,
    /// The gadgets that were there. Another one is ours.
    pub before: Vec<u64>,
}

impl ChangeError {
    /// Whether the same change can work later, without anyone doing something about it here.
    pub fn may_work_later(&self) -> bool {
        matches!(
            self,
            ChangeError::Offline
                | ChangeError::SignIn
                | ChangeError::SlowDown { .. }
                | ChangeError::Unsure { .. }
                // Such as when another connection is writing. Jira can have it, so it isn't lost.
                | ChangeError::Store(_)
        )
    }
}

fn add(
    db: &Connection,
    title: &str,
    change: &SiteChange,
    copy: Option<&Copied>,
    now: DateTime<Utc>,
) -> Result<i64, StoreError> {
    let sql = "INSERT INTO waiting_change (title, change, copy, made) VALUES (?1, ?2, ?3, ?4)";
    let copy = copy.map(to_json).transpose()?;
    let values = params![title, to_json(change)?, copy, now.timestamp_millis()];
    db.execute(sql, values)?;
    Ok(db.last_insert_rowid())
}

fn read_one(row: &Row) -> Result<Waiting, StoreError> {
    let change: SiteChange = from_json(&row.get::<_, String>(2)?)?;
    let (_, dashboard) = change.about().ok_or(StoreError::Damaged)?;
    let copy: Option<String> = row.get(3)?;
    Ok(Waiting {
        id: row.get(0)?,
        dashboard,
        title: row.get(1)?,
        change,
        copy: copy.map(|json| from_json(&json)).transpose()?,
        made: DateTime::from_timestamp_millis(row.get(4)?).ok_or(StoreError::Damaged)?,
    })
}

fn read(db: &Connection) -> Result<Vec<Waiting>, StoreError> {
    let sql = "SELECT id, title, change, copy, made FROM waiting_change ORDER BY id";
    let mut query = db.prepare_cached(sql)?;
    let mut rows = query.query([])?;
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        // One that can't be read doesn't keep the others from Jira. It stays for a newer Jirst.
        all.extend(read_one(row).ok());
    }
    Ok(all)
}

fn remove(db: &Connection, id: i64) -> Result<(), StoreError> {
    db.execute("DELETE FROM waiting_change WHERE id = ?1", [id])?;
    Ok(())
}

impl Store {
    /// The oldest first. They have to go to Jira in this order.
    pub fn waiting(&self) -> Result<Vec<Waiting>, StoreError> {
        read(&self.db)
    }

    /// Keeps a change to a gadget until Jira has it. Gives its id.
    pub fn add_waiting(
        &mut self,
        title: &str,
        change: &SiteChange,
        copy: Option<&Copied>,
        now: DateTime<Utc>,
    ) -> Result<i64, StoreError> {
        add(&self.db, title, change, copy, now)
    }

    /// Jira has this one. `made` is the id of a new gadget: when that is a copy, what makes it one
    /// waits from now on.
    pub fn finish_waiting(&mut self, done: &Waiting, made: Option<u64>) -> Result<(), StoreError> {
        let saving = self.change()?;
        remove(&saving, done.id)?;
        if let (Some(copy), Some(gadget)) = (&done.copy, made) {
            let dashboard = &done.dashboard;
            let setup = copy.setup.clone().map(|setup| SiteChange::SetUpGadget {
                dashboard: dashboard.clone(),
                gadget,
                setup,
            });
            let look = SiteChange::EditGadget {
                dashboard: dashboard.clone(),
                gadget,
                title: copy.title.clone(),
                colour: Some(copy.colour),
            };
            for change in setup.into_iter().chain([look]) {
                add(&saving, &done.title, &change, None, done.made)?;
            }
        }
        saving.commit()?;
        Ok(())
    }

    /// Jira doesn't want this one, or nobody does any more.
    pub fn refuse_waiting(&mut self, refused: &Waiting) -> Result<(), StoreError> {
        let saving = self.change()?;
        remove(&saving, refused.id)?;
        for other in read(&saving)?.iter().filter(|it| it.goes_with(refused)) {
            remove(&saving, other.id)?;
        }
        saving.commit()?;
        Ok(())
    }

    /// Someone set this gadget up another way or removed it, so what waits for it is old. `all`
    /// of it, or only its setup.
    pub(crate) fn forget_waiting(&mut self, gadget: u64, all: bool) -> Result<(), StoreError> {
        for row in self.waiting()? {
            let is_old = match row.change {
                SiteChange::SetUpGadget { gadget: it, .. } => it == gadget,
                SiteChange::MoveGadget { gadget: it, .. }
                | SiteChange::EditGadget { gadget: it, .. } => all && it == gadget,
                _ => false,
            };
            if is_old {
                remove(&self.db, row.id)?;
            }
        }
        Ok(())
    }

    /// When a new gadget was sent and the gadgets that were there before it, when it's not clear
    /// if it arrived.
    pub(super) fn before_adding(&self, change: &SiteChange) -> Result<Option<Tried>, StoreError> {
        let sql = "SELECT before FROM waiting_change WHERE change = ?1 ORDER BY id LIMIT 1";
        let row = |row: &Row| row.get::<_, Option<String>>(0);
        let before = self.db.query_row(sql, [to_json(change)?], row).optional()?;
        before.flatten().map(|json| from_json(&json)).transpose()
    }

    /// `None` when it certainly didn't arrive.
    pub(super) fn set_before_adding(
        &mut self,
        change: &SiteChange,
        before: Option<&Tried>,
    ) -> Result<(), StoreError> {
        let sql = "UPDATE waiting_change SET before = ?2
                   WHERE id = (SELECT min(id) FROM waiting_change WHERE change = ?1)";
        let before = before.map(to_json).transpose()?;
        self.db.execute(sql, params![to_json(change)?, before])?;
        Ok(())
    }
}
