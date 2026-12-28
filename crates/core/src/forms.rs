//! What Jira lets this person fill in and do, kept per space so it's known without asking.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    api::{ApiError, Client, Seen, list},
    ask::{FieldKind, FormField, Level},
    edits::{
        StatusRef,
        fields::{ORIGINAL, REMAINING},
    },
    facts::Named,
    goals::{Goal, HomeKind},
    history::Event,
    model::Reference,
    store::{Store, StoreError, read_setting, set_setting},
    sync::{RETRY_PART, SyncError, SyncEvent, Syncer, or_stop},
};

/// How long the forms and permissions of a space stay. A refusal ends it sooner.
const KEEP: TimeDelta = TimeDelta::days(1);
const LEVELS: &str = "site.levels";
/// The spaces where someone creates work items, also without a board of theirs. Their forms have to
/// be here for the next time without a connection, and stay new.
const CREATES_IN: &str = "forms.creates_in";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Purpose {
    Create,
    Edit,
}

impl Purpose {
    fn name(self) -> &'static str {
        match self {
            Purpose::Create => "create",
            Purpose::Edit => "edit",
        }
    }
}

/// What someone can fill in on a work item of one work type in one space.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    /// What is required first.
    pub fields: Vec<FormField>,
    /// Every status that this work type has there. Empty until sync knows them.
    pub statuses: Vec<StatusRef>,
    /// When Jira gave the fields.
    pub at: DateTime<Utc>,
}

macro_rules! permissions {
    ($($(#[$doc:meta])* $field:ident: $name:literal,)+) => {
        /// What this person may do in a space.
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct May {
            $($(#[$doc])* pub $field: bool,)+
            /// Make and change versions.
            pub versions: bool,
            /// Admins of the whole site can do all of the above, but not this.
            pub delete_versions: bool,
            pub components: bool,
        }

        /// What Jira calls them.
        const PERMISSIONS: &[&str] = &[$($name),+];

        impl May {
            fn of(has: impl Fn(&str) -> bool) -> May {
                May {
                    $($field: has($name),)+
                    versions: ["ADMINISTER_PROJECTS", "MANAGE_VERSIONS", "ADMINISTER"]
                        .into_iter()
                        .any(&has),
                    delete_versions: has("ADMINISTER_PROJECTS") || has("MANAGE_VERSIONS"),
                    components: has("ADMINISTER_PROJECTS") || has("ADMINISTER"),
                }
            }

            /// Until sync knows better. Jira refuses what someone may not do.
            pub fn everything() -> May {
                May::of(|_| true)
            }

            fn names(&self) -> Vec<&'static str> {
                let mut names = Vec::new();
                $(if self.$field { names.push($name); })+
                names
            }
        }
    };
}

permissions! {
    create: "CREATE_ISSUES",
    edit: "EDIT_ISSUES",
    assign: "ASSIGN_ISSUES",
    transition: "TRANSITION_ISSUES",
    /// Due dates and the order of work items.
    schedule: "SCHEDULE_ISSUES",
    delete: "DELETE_ISSUES",
    move_away: "MOVE_ISSUES",
    link: "LINK_ISSUES",
    attach: "CREATE_ATTACHMENTS",
    delete_own_attachments: "DELETE_OWN_ATTACHMENTS",
    delete_all_attachments: "DELETE_ALL_ATTACHMENTS",
    comment: "ADD_COMMENTS",
    edit_own_comments: "EDIT_OWN_COMMENTS",
    edit_all_comments: "EDIT_ALL_COMMENTS",
    delete_own_comments: "DELETE_OWN_COMMENTS",
    delete_all_comments: "DELETE_ALL_COMMENTS",
    log_work: "WORK_ON_ISSUES",
    edit_own_entries: "EDIT_OWN_WORKLOGS",
    edit_all_entries: "EDIT_ALL_WORKLOGS",
    delete_own_entries: "DELETE_OWN_WORKLOGS",
    delete_all_entries: "DELETE_ALL_WORKLOGS",
    manage_watchers: "MANAGE_WATCHERS",
    see_watchers: "VIEW_VOTERS_AND_WATCHERS",
    see_development: "VIEW_DEV_TOOLS",
    set_security: "SET_ISSUE_SECURITY",
    archive: "ARCHIVE_ISSUES",
    change_many: "BULK_CHANGE",
    administer: "ADMINISTER",
    administer_space: "ADMINISTER_PROJECTS",
    manage_versions: "MANAGE_VERSIONS",
    /// For a board, someone needs it in every space of it: see [`Store::may_sprints`].
    sprints: "MANAGE_SPRINTS_PERMISSION",
    /// Share filters and dashboards.
    share: "CREATE_SHARED_OBJECTS",
}

/// The statuses per work type of a space.
pub(crate) type Statuses = Vec<(Named, Vec<StatusRef>)>;

/// An edit form, and the ids of the space and work type it belongs to.
pub(crate) struct EditForm {
    pub space: String,
    pub work_type: String,
    pub fields: Vec<FormField>,
}

/// Something that an answer to a question told, for sync to store.
pub(crate) enum Learned {
    Form {
        space: String,
        work_type: String,
        purpose: Purpose,
        fields: Vec<FormField>,
    },
    Statuses {
        space: String,
        all: Statuses,
    },
    /// With how often that list was changed before we asked.
    Sprints(Seen, Vec<Reference>),
    Levels(DateTime<Utc>, Vec<Level>),
    /// Of one work item, as Jira gives them, and when we asked.
    WebLinks(u64, Vec<Value>, Instant),
    History(u64, Vec<Event>),
    /// The title of a page in Confluence. `None` when this person can't read it.
    Page(String, Option<String>),
    Homes(HomeKind, Vec<Goal>),
}

/// When Jira gave the classification levels, and those.
pub(crate) type Levels = (DateTime<Utc>, Vec<Level>);

/// Where questions leave what they learned.
pub(crate) type LearnedSlot = Arc<Mutex<Vec<Learned>>>;

/// What this form has, with what is required first. Jira doesn't give the order of its own form.
pub(crate) fn form_fields<'a>(all: impl Iterator<Item = (&'a str, &'a Value)>) -> Vec<FormField> {
    let mut fields = Vec::new();
    for (id, field) in all {
        // Jira gives the place in the order itself, and refuses one that comes along.
        let custom = field["schema"]["custom"].as_str().unwrap_or_default();
        if custom.ends_with(":gh-lexo-rank") {
            continue;
        }
        let field = FormField::of(id, field);
        if field.kind != FieldKind::Time {
            fields.push(field);
            continue;
        }
        // One field to Jira, and two to everyone who looks at it.
        for (id, name) in [
            (ORIGINAL, "Original estimate"),
            (REMAINING, "Remaining estimate"),
        ] {
            fields.push(FormField {
                id: id.into(),
                name: name.into(),
                required: field.required && id == ORIGINAL,
                ..field.clone()
            });
        }
    }
    fields.sort_by_cached_key(|field| (!field.required, field.name.to_lowercase()));
    fields
}

/// Spaces go by id here, because a space can get another key.
impl Client {
    pub(crate) fn edit_form(&self, item: u64) -> Result<EditForm, ApiError> {
        let path = format!("/rest/api/3/issue/{item}");
        // Not both in one request, because then the form has only these two fields.
        let answer = self.get(&path, &[("fields", "project,issuetype")])?;
        let form = self.get(&format!("{path}/editmeta"), &[])?;
        let id = |field: &str| {
            let id = answer["fields"][field]["id"].as_str().map(String::from);
            id.ok_or_else(|| ApiError::Unexpected("a work item without space or work type".into()))
        };
        let fields = form["fields"].as_object();
        let fields = fields.into_iter().flatten();
        Ok(EditForm {
            space: id("project")?,
            work_type: id("issuetype")?,
            fields: form_fields(fields.map(|(id, field)| (id.as_str(), field))),
        })
    }

    pub(crate) fn create_form(
        &self,
        space: &str,
        work_type: &str,
    ) -> Result<Vec<FormField>, ApiError> {
        let path = format!("/rest/api/3/issue/createmeta/{space}/issuetypes/{work_type}");
        let all = self.pages(&path, "fields", 200, &[])?;
        let field = |field: &'_ Value| field["fieldId"].as_str().map(String::from);
        let all: Vec<(String, Value)> = all
            .into_iter()
            .filter_map(|mut it| {
                // Jira fills it in, such as the reporter, and doesn't say with what.
                if it["hasDefaultValue"] == true && it["defaultValue"].is_null() {
                    it["required"] = false.into();
                }
                Some((field(&it)?, it))
            })
            .collect();
        Ok(form_fields(all.iter().map(|(id, field)| (&**id, field))))
    }

    /// The work types that this person can create in a space.
    pub(crate) fn work_types_of(&self, space: &str) -> Result<Vec<Named>, ApiError> {
        let path = format!("/rest/api/3/issue/createmeta/{space}/issuetypes");
        let all = self.pages(&path, "issueTypes", 50, &[])?;
        Ok(all.iter().filter_map(named).collect())
    }

    pub(crate) fn statuses_of(&self, space: &str) -> Result<Statuses, ApiError> {
        let all = self.whole_list(&format!("/rest/api/3/project/{space}/statuses"))?;
        let of_type = |work_type: &Value| {
            let statuses = work_type["statuses"].as_array()?;
            let statuses = statuses.iter().filter_map(StatusRef::of).collect();
            Some((named(work_type)?, statuses))
        };
        Ok(all.iter().filter_map(of_type).collect())
    }

    pub(crate) fn permissions(&self, space: &str) -> Result<May, ApiError> {
        let wanted = PERMISSIONS.join(",");
        let query = [("projectId", space), ("permissions", &wanted)];
        let answer = self.get("/rest/api/3/mypermissions", &query)?;
        let all = &answer["permissions"];
        if !all.is_object() {
            return Err(ApiError::Unexpected("no permissions".into()));
        }
        Ok(May::of(|name| all[name]["havePermission"] == true))
    }

    /// The boards of a space, as id and name.
    pub(crate) fn boards_of(&self, space: &str) -> Result<Vec<(u64, String)>, ApiError> {
        let query = [("projectKeyOrId", space)];
        let all = self.pages("/rest/agile/1.0/board", "values", 50, &query)?;
        let board =
            |board: &Value| Some((board["id"].as_u64()?, board["name"].as_str()?.to_string()));
        Ok(all.iter().filter_map(board).collect())
    }

    pub(crate) fn levels(&self) -> Result<Vec<Level>, ApiError> {
        let query = [("status", "PUBLISHED"), ("orderBy", "rank")];
        let mut answer = self.get("/rest/api/3/classification-levels", &query)?;
        let text = |value: &Value| {
            let text = value.as_str().filter(|text| !text.is_empty());
            text.map(String::from)
        };
        let level = |level: &Value| {
            Some(Level {
                id: text(&level["id"])?,
                name: text(&level["name"])?,
                colour: text(&level["color"]),
                description: text(&level["description"]),
            })
        };
        let all = list(&mut answer, "classifications")?;
        Ok(all.iter().filter_map(level).collect())
    }
}

fn named(value: &Value) -> Option<Named> {
    Some(Named {
        id: value["id"].as_str()?.into(),
        name: value["name"].as_str()?.into(),
    })
}

/// Where someone created something, see [`CREATES_IN`].
fn creates_in(db: &Connection) -> Result<BTreeSet<String>, StoreError> {
    let all = read_setting(db, CREATES_IN)?;
    Ok(all.map_or_else(BTreeSet::new, |json| from_json(&json).unwrap_or_default()))
}

/// Someone creates a work item in this space, or it is gone.
pub(crate) fn keep_creates_in(
    db: &Connection,
    space: &str,
    is_there: bool,
) -> Result<(), StoreError> {
    let mut all = creates_in(db)?;
    let is_other = match is_there {
        true => all.insert(space.into()),
        false => all.remove(space),
    };
    if is_other {
        set_setting(db, CREATES_IN, &to_json(&all)?)?;
    }
    Ok(())
}

impl Store {
    /// What someone can fill in. Both are ids. `None` when Jirst has to ask first, also after an
    /// update of Jirst that knows more kinds of fields.
    pub fn form(
        &self,
        space: &str,
        work_type: &str,
        purpose: Purpose,
    ) -> Result<Option<Form>, StoreError> {
        let sql = "SELECT fields, at, list FROM form LEFT JOIN statuses USING (space, work_type)
                   WHERE space = ?1 AND work_type = ?2 AND purpose = ?3";
        let mut query = self.db.prepare_cached(sql)?;
        let found = query.query_row([space, work_type, purpose.name()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        });
        let found: Option<(String, i64, Option<String>)> = found.optional()?;
        let Some((fields, at, statuses)) = found else {
            return Ok(None);
        };
        let Ok(mut fields) = serde_json::from_str::<Vec<FormField>>(&fields) else {
            return Ok(None);
        };
        for field in &mut fields {
            // Jira's form has one name for the two of them.
            if (field.id == ORIGINAL || field.id == REMAINING)
                && let Some(name) = self.field_name(&field.id)?
            {
                field.name = name;
            }
        }
        let statuses = statuses.and_then(|list| serde_json::from_str(&list).ok());
        Ok(Some(Form {
            fields,
            statuses: statuses.unwrap_or_default(),
            at: DateTime::from_timestamp_millis(at).ok_or(StoreError::Damaged)?,
        }))
    }

    /// The work types that someone can create in the space with this id: the common ones first,
    /// then the larger ones, and sub-tasks last. `None` when sync doesn't know yet.
    pub fn create_types(&self, space: &str) -> Result<Option<Vec<Named>>, StoreError> {
        // One form can be here without the others, also after an update threw them away.
        let sql = "SELECT 1 FROM permission WHERE space = ?1 AND at = -1";
        if self.may(space)?.is_none() || self.db.prepare_cached(sql)?.exists([space])? {
            return Ok(None);
        }
        let sql = "SELECT id, name FROM form JOIN reference ON id = work_type
                   WHERE kind = 'work_type' AND space = ?1 AND purpose = ?2
                   ORDER BY CASE coalesce(json_extract(json, '$.hierarchyLevel'), 0)
                       WHEN 0 THEN 0 WHEN -1 THEN 2 ELSE 1 END, position";
        let mut query = self.db.prepare_cached(sql)?;
        let all = query.query_map([space, Purpose::Create.name()], |row| {
            Ok(Named {
                id: row.get::<_, String>(0)?.into(),
                name: row.get::<_, String>(1)?.into(),
            })
        })?;
        Ok(Some(all.collect::<rusqlite::Result<_>>()?))
    }

    /// What this person may do in the space with this id. `None` when sync doesn't know yet.
    pub fn may(&self, space: &str) -> Result<Option<May>, StoreError> {
        let sql = "SELECT list FROM permission WHERE space = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let list: Option<String> = query.query_row([space], |row| row.get(0)).optional()?;
        let names = list.and_then(|list| serde_json::from_str::<Vec<String>>(&list).ok());
        Ok(names.map(|names| May::of(|name| names.iter().any(|it| it == name))))
    }

    /// Whether this person may change the sprints of a board with work items of these spaces.
    pub fn may_sprints(&self, spaces: &[String]) -> Result<bool, StoreError> {
        for space in spaces {
            if !self.may(space)?.is_some_and(|may| may.sprints) {
                return Ok(false);
            }
        }
        Ok(!spaces.is_empty())
    }

    fn field_name(&self, id: &str) -> Result<Option<String>, StoreError> {
        let sql = "SELECT name FROM reference WHERE kind = 'field' AND id = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        Ok(query.query_row([id], |row| row.get(0)).optional()?)
    }

    /// Whether Jira takes the value of this field as only its id: a team or an Atlassian project.
    pub(crate) fn takes_only_id(&self, field: &str) -> Result<bool, StoreError> {
        let sql = "SELECT 1 FROM reference WHERE kind = 'field' AND id = ?1
                   AND json_extract(json, '$.schema.type') IN ('team', 'atlas-project')";
        Ok(self.db.prepare_cached(sql)?.exists([field])?)
    }

    pub(crate) fn save_form(
        &mut self,
        space: &str,
        work_type: &str,
        purpose: Purpose,
        fields: &[FormField],
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let saving = self.change()?;
        write_form(&saving, space, work_type, purpose, fields, at)?;
        Ok(saving.commit()?)
    }

    pub(crate) fn save_statuses(&mut self, space: &str, all: &Statuses) -> Result<(), StoreError> {
        let saving = self.change()?;
        write_statuses(&saving, space, all)?;
        Ok(saving.commit()?)
    }

    /// Replaces everything about creating in a space, and what someone may do there.
    pub fn save_space(
        &mut self,
        space: &str,
        forms: &[(Named, Vec<FormField>)],
        statuses: &Statuses,
        may: &May,
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let saving = self.change()?;
        let sql = "DELETE FROM form WHERE space = ?1 AND purpose = ?2";
        saving.execute(sql, [space, Purpose::Create.name()])?;
        for (work_type, fields) in forms {
            write_form(&saving, space, &work_type.id, Purpose::Create, fields, at)?;
        }
        write_statuses(&saving, space, statuses)?;
        let sql = "INSERT OR REPLACE INTO permission (space, list, at) VALUES (?1, ?2, ?3)";
        let values = params![space, to_json(&may.names())?, at.timestamp_millis()];
        saving.execute(sql, values)?;
        Ok(saving.commit()?)
    }

    /// Whether it's time to ask again what someone can do in a space.
    pub fn is_space_due(&self, space: &str, now: DateTime<Utc>) -> Result<bool, StoreError> {
        let sql = "SELECT 1 FROM permission WHERE space = ?1 AND at BETWEEN ?2 AND ?3";
        let times = [now - KEEP, now].map(|time| time.timestamp_millis());
        let mut query = self.db.prepare_cached(sql)?;
        Ok(!query.exists(params![space, times[0], times[1]])?)
    }

    pub(crate) fn ask_space_again(&mut self, space: &str) -> Result<(), StoreError> {
        let sql = "UPDATE permission SET at = 0 WHERE space = ?1 AND at > 0";
        self.db.execute(sql, [space])?;
        Ok(())
    }

    pub(crate) fn levels(&self) -> Result<Option<Levels>, StoreError> {
        Ok(self.setting(LEVELS)?.and_then(|json| from_json(&json).ok()))
    }
}

/// The fields of the form for a new work item. Both are ids.
pub(crate) fn create_fields(
    db: &Connection,
    space: &str,
    work_type: &str,
) -> Result<Option<Vec<FormField>>, StoreError> {
    let sql = "SELECT fields FROM form WHERE space = ?1 AND work_type = ?2 AND purpose = ?3";
    let mut query = db.prepare_cached(sql)?;
    let found = query.query_row([space, work_type, Purpose::Create.name()], |row| row.get(0));
    let found: Option<String> = found.optional()?;
    Ok(found.and_then(|json| from_json(&json).ok()))
}

fn write_form(
    saving: &Transaction,
    space: &str,
    work_type: &str,
    purpose: Purpose,
    fields: &[FormField],
    at: DateTime<Utc>,
) -> Result<(), StoreError> {
    let sql = "INSERT OR REPLACE INTO form (space, work_type, purpose, fields, at)
               VALUES (?1, ?2, ?3, ?4, ?5)";
    saving.prepare_cached(sql)?.execute(params![
        space,
        work_type,
        purpose.name(),
        to_json(&fields)?,
        at.timestamp_millis(),
    ])?;
    Ok(())
}

fn write_statuses(saving: &Transaction, space: &str, all: &Statuses) -> Result<(), StoreError> {
    saving.execute("DELETE FROM statuses WHERE space = ?1", [space])?;
    for (work_type, statuses) in all {
        let sql = "INSERT OR REPLACE INTO statuses (space, work_type, list) VALUES (?1, ?2, ?3)";
        let values = params![space, &*work_type.id, to_json(statuses)?];
        saving.prepare_cached(sql)?.execute(values)?;
    }
    Ok(())
}

pub(crate) fn to_json(value: &impl Serialize) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::Damaged)
}

pub(crate) fn from_json<T: DeserializeOwned>(json: &str) -> Result<T, StoreError> {
    serde_json::from_str(json).map_err(|_| StoreError::Damaged)
}

/// The spaces whose forms didn't come, and when to try them again.
#[derive(Default)]
pub(crate) struct Forms {
    pub learned: LearnedSlot,
    /// When sync itself last fetched the web links of a work item.
    pub web_links_at: HashMap<u64, Instant>,
    pub(crate) not_before: HashMap<String, Instant>,
}

impl Syncer {
    /// Stores what the answers to questions told.
    pub(crate) fn keep_learned(&mut self) -> Result<(), SyncError> {
        let learned = self.forms.learned.lock();
        let learned = std::mem::take(&mut *learned.unwrap_or_else(PoisonError::into_inner));
        for learned in learned {
            match learned {
                Learned::Form {
                    space,
                    work_type,
                    purpose,
                    fields,
                } => {
                    let store = &mut self.store;
                    store.save_form(&space, &work_type, purpose, &fields, Utc::now())?;
                }
                Learned::Statuses { space, all } => self.store.save_statuses(&space, &all)?,
                Learned::Sprints(seen, all) => {
                    let store = || self.store.save_references(&all);
                    if self.client.unless_changed(&seen, store).transpose()? == Some(true) {
                        self.send(SyncEvent::ReferencesChanged);
                    }
                }
                Learned::Levels(at, all) => {
                    set_setting(&self.store.db, LEVELS, &to_json(&(at, all))?)?;
                }
                Learned::WebLinks(item, all, asked) => {
                    let ours = self.forms.web_links_at.get(&item);
                    if ours.is_none_or(|at| *at <= asked) {
                        self.store.save_web_links(item, &all)?;
                    }
                }
                Learned::Homes(kind, all) => self.keep_homes(kind, &all)?,
                Learned::History(item, all) => {
                    self.store.save_history(item, &all, Utc::now())?;
                }
                Learned::Page(page, title) => {
                    self.store.save_page_title(&page, title.as_deref())?;
                }
            }
        }
        Ok(())
    }

    /// Fetches what someone can create and do in the spaces on the screen, and where they created
    /// something, once a day. An error of Jira is none here, because without them Jirst asks when
    /// someone needs them.
    pub(crate) fn fetch_forms(&mut self, now: DateTime<Utc>) -> Result<(), SyncError> {
        let mut all: BTreeSet<String> = self.boards.spaces().into_iter().collect();
        all.extend(creates_in(&self.store.db)?);
        for space in all {
            let waits = self.forms.not_before.get(&space);
            if waits.is_some_and(|at| *at > Instant::now())
                || !self.store.is_space_due(&space, now)?
            {
                continue;
            }
            if let Some(error) = or_stop(self.fetch_forms_of(&space, now))? {
                if matches!(error, SyncError::Api(ApiError::NotFound)) {
                    // To a dead token, everything is gone.
                    self.check_sign_in()?;
                    keep_creates_in(&self.store.db, &space, false)?;
                }
                let later = Instant::now() + RETRY_PART;
                self.forms.not_before.insert(space, later);
            }
        }
        Ok(())
    }

    fn fetch_forms_of(&mut self, space: &str, now: DateTime<Utc>) -> Result<(), SyncError> {
        self.check_stop()?;
        let statuses = self.client.statuses_of(space)?;
        let work_types = match self.client.work_types_of(space) {
            Ok(all) => all,
            // For someone who can't create anything there.
            Err(ApiError::NotAllowed | ApiError::NotFound) => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        let mut forms = Vec::new();
        for work_type in work_types {
            self.check_stop()?;
            self.do_what_someone_waits_for()?;
            let fields = self.client.create_form(space, &work_type.id)?;
            forms.push((work_type, fields));
        }
        // Last, because an edit that went in between can have shown that they changed.
        let may = self.client.permissions(space)?;
        // To a dead token, Jira gives forms without fields.
        self.check_sign_in()?;
        self.store.save_space(space, &forms, &statuses, &may, now)?;
        self.forms.not_before.remove(space);
        // Not with `send`, because Jira's answers about the open board are still right.
        let _ = self.events.try_send(SyncEvent::ReferencesChanged);
        Ok(())
    }

    /// Jira didn't take a field, so what we know about its form is old.
    pub(crate) fn ask_forms_again(&mut self, item: u64) -> Result<(), SyncError> {
        let form = self.client.edit_form(item).map_err(SyncError::from);
        let form = match form {
            Ok(form) => form,
            Err(error) => return or_stop(Err(error)).map(drop),
        };
        self.check_sign_in()?;
        self.store.ask_space_again(&form.space)?;
        self.store.save_form(
            &form.space,
            &form.work_type,
            Purpose::Edit,
            &form.fields,
            Utc::now(),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{model::RefKind, store::DbKey};

    #[test]
    fn work_types_to_create() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jirst.db");
        let mut store = Store::open(&path, &DbKey::random().unwrap()).unwrap();
        let of = |(id, name, level): (&str, &str, i64)| Reference {
            kind: RefKind::WorkType,
            id: id.into(),
            name: name.into(),
            json: json!({"id": id, "name": name, "hierarchyLevel": level}),
        };
        let types = [
            ("3", "Sub-task", -1),
            ("1", "Epic", 1),
            ("2", "Task", 0),
            ("4", "Bug", 0),
            ("5", "Of another space", 0),
        ];
        let all = types.map(of);
        store.replace_references(RefKind::WorkType, &all).unwrap();
        let form = |id: &str| {
            let (id, name) = (id.into(), "Older name".into());
            (Named { id, name }, Vec::new())
        };
        // One form that was asked for says nothing about the others.
        store
            .save_form("9", "2", Purpose::Create, &[], Utc::now())
            .unwrap();
        assert!(store.create_types("9").unwrap().is_none());
        let forms = ["1", "2", "3", "4"].map(form);
        store
            .save_space("9", &forms, &Vec::new(), &May::default(), Utc::now())
            .unwrap();
        let types = store.create_types("9").unwrap().unwrap();
        let names: Vec<&str> = types.iter().map(|it| &*it.name).collect();
        assert_eq!(names, ["Task", "Bug", "Epic", "Sub-task"]);

        // Nothing to create there is an answer.
        store
            .save_space("9", &[], &Vec::new(), &May::default(), Utc::now())
            .unwrap();
        assert!(store.create_types("9").unwrap().unwrap().is_empty());
        store.ask_space_again("9").unwrap();
        assert!(store.create_types("9").unwrap().unwrap().is_empty());

        // As after an update that threw the forms away, and with one of them asked for since.
        let sql = "DELETE FROM form; UPDATE permission SET at = -1;";
        store.db.execute_batch(sql).unwrap();
        store
            .save_form("9", "2", Purpose::Create, &[], Utc::now())
            .unwrap();
        store.ask_space_again("9").unwrap();
        assert!(store.create_types("9").unwrap().is_none());
        assert!(store.is_space_due("9", Utc::now()).unwrap());
    }

    #[test]
    fn form_without_rank() {
        let field = |custom: &str| {
            json!({"name": "Order", "operations": ["set"], "schema": {"type": "any",
                "custom": format!("com.pyxis.greenhopper.jira:{custom}")}})
        };
        let all = [("1", field("gh-lexo-rank")), ("2", field("gh-sprint"))];
        let fields = form_fields(all.iter().map(|(id, field)| (*id, field)));
        let ids: Vec<&str> = fields.iter().map(|it| &*it.id).collect();
        assert_eq!(ids, ["2"]);
    }
}
