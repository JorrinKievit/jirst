//! Jira's dashboards and their gadgets: what they are, what each gadget is set up to show, and how
//! they are kept in the local copy.

mod fill;
mod kinds;
mod setup;
#[cfg(test)]
mod tests;
mod visit;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use fill::{
    Activity, Bubble, Content, Count, Did, Filled, Health, Here, Left, Problem, Shared, SpaceRow,
    StarredFilter, VersionDue, VersionOn, fill, jql_of,
};
pub use kinds::{Asks, GadgetKind, KINDS};
pub use setup::{
    BubbleSize, MarkedVersions, Scale, Setup, SetupFrom, SetupState, SortBy, Text, WhichTime,
    setup_of, stored_setup,
};
pub(crate) use setup::{LONGEST_SETUP, setup_in};
pub(crate) use visit::{DashboardSlot, Dashboards};

use crate::{
    edits::Person,
    forms::{from_json, to_json},
    jql::Names,
    model::{RefKind, Reference},
    site_changes::{DashboardForm, Share},
    store::{Store, StoreError},
};

/// Where sync reads how Jirst set a gadget up, next to Jira's own.
pub(crate) const OURS: &str = "jirst.setup";
/// Jirst never writes this one.
pub(crate) const JIRAS: &str = "config";
/// A JSON list of ids.
const STARRED: &str = "app.starred_dashboards";

#[derive(Clone, PartialEq)]
pub struct Dashboard {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The default dashboard has none.
    pub owner: Option<Person>,
    pub viewers: Vec<Share>,
    pub editors: Vec<Share>,
    pub may_edit: bool,
    /// The one that everyone at the site starts with.
    pub is_default: bool,
    pub starred_in_jira: bool,
    /// For the browser.
    pub url: String,
}

impl Dashboard {
    fn of(reference: &Reference) -> Dashboard {
        let json = &reference.json;
        let DashboardForm {
            name,
            description,
            viewers,
            editors,
        } = DashboardForm::of(json);
        // Jira gives the address of the page without the site.
        let site = json["self"].as_str().and_then(|it| it.split_once("/rest/"));
        let page = json["view"].as_str().unwrap_or_default();
        Dashboard {
            id: reference.id.clone(),
            name,
            description,
            owner: Person::of(&json["owner"]),
            viewers,
            editors,
            may_edit: json["isWritable"] == true,
            is_default: json["systemDashboard"] == true,
            starred_in_jira: json["isFavourite"] == true,
            url: format!("{}{page}", site.map_or("", |(site, _)| site)),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Gadget {
    pub id: u64,
    pub kind: Kind,
    /// In the language of whoever added it.
    pub title: Option<String>,
    pub colour: GadgetColour,
    /// Both start at 0.
    pub row: u16,
    pub column: u16,
    pub setup: SetupState,
}

#[derive(Clone, PartialEq)]
pub enum Kind {
    Known(&'static GadgetKind),
    /// Of an add-on, or something else that only Jira can show.
    Browser {
        name: String,
    },
}

impl Kind {
    /// `json` is a gadget on a dashboard, or one that can be added.
    pub(crate) fn of(json: &Value) -> Kind {
        let module = module(json).unwrap_or_default();
        let known = KINDS.iter().find(|kind| {
            let (plugin, id) = module.split_once(':').unwrap_or_default();
            plugin == kind.plugin && id == kind.id
        });
        let title = json["title"].as_str().map(str::trim).unwrap_or_default();
        match known {
            Some(kind) => Kind::Known(kind),
            None if title.is_empty() => Kind::Browser {
                name: module.rsplit(':').next().unwrap_or_default().into(),
            },
            None => Kind::Browser { name: title.into() },
        }
    }
}

/// Such as `com.atlassian.jira.gadgets:pie-chart-gadget`.
fn module(json: &Value) -> Option<&str> {
    let of_address = || {
        let address = json["uri"].as_str()?;
        address
            .split_once("rest/gadgets/1.0/g/")?
            .1
            .split('/')
            .next()
    };
    json["moduleKey"].as_str().or_else(of_address)
}

/// The eight that Jira has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GadgetColour {
    #[default]
    Blue,
    Red,
    Yellow,
    Green,
    Cyan,
    Purple,
    Gray,
    White,
}

/// A gadget as Jira gives it, with what is stored with it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct RawGadget {
    pub json: Value,
    /// From [`stored_setup`].
    pub ours: Option<Value>,
    /// The setup that someone made in the browser.
    pub jiras: Option<Value>,
    /// Jira didn't give one of them, or nobody asked yet. So nobody knows what it shows.
    #[serde(default)]
    pub failed: bool,
}

impl RawGadget {
    /// Without what is stored with it.
    pub(crate) fn new(json: Value) -> RawGadget {
        RawGadget {
            json,
            ours: None,
            jiras: None,
            failed: false,
        }
    }

    pub(crate) fn id(&self) -> Option<u64> {
        self.json["id"].as_u64()
    }

    /// Where it is, to see whether someone changed the dashboard.
    pub(crate) fn place(&self) -> [&Value; 3] {
        let place = &self.json["position"];
        [&self.json["id"], &place["row"], &place["column"]]
    }

    fn read(&self, mine: Option<&Setup>, names: &Names) -> Option<Gadget> {
        let place = |name: &str| self.json["position"][name].as_u64()?.try_into().ok();
        let kind = Kind::of(&self.json);
        let setup = match &kind {
            Kind::Known(_) if self.failed && mine.is_none() => SetupState::Asks {
                known: Setup::default(),
            },
            Kind::Known(kind) => {
                setup_of(kind, mine, self.ours.as_ref(), self.jiras.as_ref(), names)
            }
            Kind::Browser { .. } => SetupState::Ready {
                setup: Setup::default(),
                from: SetupFrom::Nothing,
            },
        };
        let title = self.json["title"].as_str().map(str::trim);
        Some(Gadget {
            id: self.id()?,
            kind,
            title: title.filter(|it| !it.is_empty()).map(String::from),
            colour: serde_json::from_value(self.json["color"].clone()).unwrap_or_default(),
            row: place("row").unwrap_or_default(),
            column: place("column").unwrap_or_default(),
            setup,
        })
    }
}

impl Store {
    /// In Jira's order.
    pub fn dashboards(&self) -> Result<Vec<Dashboard>, StoreError> {
        let all = self.references_in_order(RefKind::Dashboard)?;
        Ok(all.iter().map(Dashboard::of).collect())
    }

    /// From top to bottom, and in a row from left to right. `None` for a dashboard that wasn't
    /// opened yet.
    pub fn gadgets(
        &self,
        dashboard: &str,
        names: &Names,
    ) -> Result<Option<Vec<Gadget>>, StoreError> {
        let Some(raw) = self.raw_gadgets(dashboard)? else {
            return Ok(None);
        };
        let mut all = Vec::with_capacity(raw.len());
        for gadget in &raw {
            let mine = gadget.id().map(|id| self.my_setup(id)).transpose()?;
            all.extend(gadget.read(mine.flatten().as_ref(), names));
        }
        all.sort_by_key(|gadget| (gadget.row, gadget.column));
        Ok(Some(all))
    }

    pub(crate) fn raw_gadgets(
        &self,
        dashboard: &str,
    ) -> Result<Option<Vec<RawGadget>>, StoreError> {
        let sql = "SELECT gadgets FROM dashboard WHERE id = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let json: Option<String> = query.query_row([dashboard], |row| row.get(0)).optional()?;
        // What can't be read is fetched again.
        Ok(json.and_then(|json| from_json(&json).ok()))
    }

    /// Replaces the gadgets of a dashboard. Tells whether that changed anything.
    pub fn save_gadgets(&mut self, dashboard: &str, all: &[RawGadget]) -> Result<bool, StoreError> {
        let sql = "INSERT INTO dashboard (id, gadgets) VALUES (?1, ?2)
                   ON CONFLICT (id) DO UPDATE SET gadgets = ?2 WHERE gadgets <> ?2";
        Ok(self.db.execute(sql, params![dashboard, to_json(&all)?])? > 0)
    }

    /// Takes over what Jira has now of the gadgets of an opened dashboard, without asking for
    /// their setup again. Nothing is stored yet with `made`, and nobody asked that about others
    /// that are new.
    pub(crate) fn place_gadgets(
        &mut self,
        dashboard: &str,
        now: &[Value],
        made: Option<u64>,
    ) -> Result<(), StoreError> {
        let Some(old) = self.raw_gadgets(dashboard)? else {
            return Ok(());
        };
        let place = |json: &Value| {
            let known = old.iter().find(|it| it.json["id"] == json["id"]);
            RawGadget {
                json: json.clone(),
                ours: known.and_then(|it| it.ours.clone()),
                jiras: known.and_then(|it| it.jiras.clone()),
                failed: match known {
                    Some(known) => known.failed,
                    None => made.is_none() || json["id"].as_u64() != made,
                },
            }
        };
        self.save_gadgets(dashboard, &now.iter().map(place).collect::<Vec<_>>())
            .map(drop)
    }

    /// Keeps the setup that a gadget just got in Jira. It takes the place of the own one of this
    /// person.
    pub(crate) fn save_setup(
        &mut self,
        dashboard: &str,
        gadget: u64,
        ours: Value,
        jiras: Option<Value>,
    ) -> Result<(), StoreError> {
        if let Some(mut all) = self.raw_gadgets(dashboard)? {
            for one in all.iter_mut().filter(|it| it.id() == Some(gadget)) {
                (one.ours, one.jiras) = (Some(ours.clone()), jiras.clone());
                one.failed = false;
            }
            self.save_gadgets(dashboard, &all)?;
        }
        self.set_my_setup(gadget, None)
    }

    fn my_setup(&self, gadget: u64) -> Result<Option<Setup>, StoreError> {
        let sql = "SELECT setup FROM my_setup WHERE gadget = ?1";
        let mut query = self.db.prepare_cached(sql)?;
        let json: Option<String> = query
            .query_row([gadget as i64], |row| row.get(0))
            .optional()?;
        Ok(json.and_then(|json| from_json(&json).ok()))
    }

    /// Sets a gadget up for this person only, for someone who may not edit the dashboard. `None`
    /// goes back to the setup that everyone has. When it is about another board,
    /// [`SyncHandle::open_dashboard`](crate::sync::SyncHandle::open_dashboard) with the same
    /// dashboard fetches that at once.
    pub fn set_my_setup(&mut self, gadget: u64, setup: Option<&Setup>) -> Result<(), StoreError> {
        match setup {
            Some(setup) => {
                let sql = "INSERT OR REPLACE INTO my_setup (gadget, setup) VALUES (?1, ?2)";
                self.db
                    .execute(sql, params![gadget as i64, to_json(setup)?])?;
            }
            None => {
                let sql = "DELETE FROM my_setup WHERE gadget = ?1";
                self.db.execute(sql, [gadget as i64])?;
            }
        }
        Ok(())
    }

    /// The ids of the starred ones. Those of Jira until someone stars one here, because Jira
    /// doesn't let Jirst change its own.
    pub fn starred_dashboards(&self) -> Result<Vec<String>, StoreError> {
        let own = self.setting(STARRED)?;
        if let Some(own) = own.and_then(|json| from_json(&json).ok()) {
            return Ok(own);
        }
        let all = self.dashboards()?.into_iter();
        Ok(all
            .filter(|it| it.starred_in_jira)
            .map(|it| it.id)
            .collect())
    }

    pub fn star_dashboard(&mut self, id: &str, on: bool) -> Result<(), StoreError> {
        let mut all = self.starred_dashboards()?;
        all.retain(|it| it != id);
        if on {
            all.push(id.into());
        }
        self.set_setting(STARRED, &to_json(&all)?)
    }
}
