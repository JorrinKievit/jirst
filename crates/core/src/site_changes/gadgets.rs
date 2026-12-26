//! Changes to dashboards and the gadgets on them.

use serde_json::{Map, Value, json};
use ureq::http::Method;

use chrono::Utc;

use super::{
    ChangeError, DashboardForm, Done, Form, MAY_STILL_COME, Run, Share, SiteChange, Stop, body,
    can_send, refused, waiting::Tried,
};
use crate::{
    api::{ApiError, DASHBOARDS, reference},
    dashboards::{JIRAS, Kind, LONGEST_SETUP, OURS, RawGadget, Setup, stored_setup},
    model::RefKind,
    sync::{Command, SyncEvent},
};

const SOMEONE_ELSE: &str = "Someone changed this dashboard.";
const MAYBE_OURS: &str =
    "The dashboard has a new gadget like this one. If it isn't yours, add the gadget again.";

pub(super) fn position((row, column): (u16, u16)) -> Value {
    json!({"row": row, "column": column})
}

fn gadget(dashboard: &str, id: u64) -> String {
    format!("{DASHBOARDS}/{dashboard}/gadget/{id}")
}

fn property(dashboard: &str, gadget: u64) -> String {
    format!("{DASHBOARDS}/{dashboard}/items/{gadget}/properties/{OURS}")
}

/// Jira says that this worked, and then leaves them out.
fn no_new_public_editors(old: &[Share], new: &[Share]) -> Result<(), Stop> {
    let is_new = |share: &Share| new.contains(share) && !old.contains(share);
    match is_new(&Share::Everyone) || is_new(&Share::Public) {
        true => Err(refused(
            "Jira doesn't let everyone edit a dashboard. Choose groups, spaces or people.",
        )
        .into()),
        false => Ok(()),
    }
}

impl Run<'_> {
    pub(super) fn create_dashboard(
        &self,
        change: &SiteChange,
        copy: Option<&str>,
        form: &DashboardForm,
    ) -> Done {
        can_send(&form.viewers)?;
        can_send(&form.editors)?;
        no_new_public_editors(&[], &form.editors)?;
        // Every person can have a name only once.
        let find = || {
            let mine = [("filter", "my")];
            let all = self.client.pages(DASHBOARDS, "dashboards", 100, &mine)?;
            let dashboard = |json| reference(RefKind::Dashboard, json);
            all.into_iter().map(dashboard).collect()
        };
        let path = match copy {
            Some(id) => format!("{DASHBOARDS}/{id}/copy"),
            None => DASHBOARDS.into(),
        };
        let kind = RefKind::Dashboard;
        let made = self.create_named(change, kind, form, find, &path, &form.body())?;
        if let Some(id) = &made {
            if let Some(from) = copy {
                // ponytail: the copy is there, so this doesn't fail it. A gadget that misses its
                // setup asks for it. Say which ones when that turns out to happen.
                let _ = self.copy_setups(from, id);
            }
            // As Jira does.
            self.home.store(|store| {
                store.star_dashboard(id, true)?;
                match copy {
                    // Nobody has to wait to see that it is empty.
                    None => store.save_gadgets(id, &[]).map(drop),
                    Some(_) => Ok(()),
                }
            })?;
        }
        Ok(made)
    }

    /// Jira copies its own setup of every gadget, and ours only for some kinds.
    fn copy_setups(&self, from: &str, to: &str) -> Result<(), Stop> {
        let copies = self.client.gadgets(to)?;
        for old in self.client.gadgets(from)? {
            let new = copies.iter().find(|it| it["position"] == old["position"]);
            let ids = new.and_then(|new| old["id"].as_u64().zip(new["id"].as_u64()));
            let Some((old, new)) = ids else { continue };
            let Some(ours) = self.client.gadget_property(from, old, OURS)? else {
                continue;
            };
            if self.client.gadget_property(to, new, OURS)?.is_none() {
                self.put(&property(to, new), &ours)?;
            }
        }
        Ok(())
    }

    pub(super) fn edit_dashboard(
        &self,
        id: &str,
        from: &DashboardForm,
        to: &DashboardForm,
    ) -> Result<(), Stop> {
        self.edit(RefKind::Dashboard, id, from, to, |now, changes| {
            // What isn't sent goes away.
            let now = DashboardForm::of(now);
            let mut all: Map<String, Value> = now.json();
            all.extend(changes);
            let new: DashboardForm = serde_json::from_value(Value::Object(all.clone()))
                .map_err(|_| refused("Jirst can't read this dashboard."))?;
            can_send(&new.viewers)?;
            can_send(&new.editors)?;
            no_new_public_editors(&now.editors, &new.editors)?;
            let path = format!("{DASHBOARDS}/{id}");
            self.put(&path, &body::<DashboardForm>(all))
        })
    }

    pub(super) fn add_gadget(
        &self,
        change: &SiteChange,
        dashboard: &str,
        kind: &str,
        at: (u16, u16),
    ) -> Done {
        let is_it = |json: &Value| matches!(Kind::of(json), Kind::Known(it) if it.id == kind);
        // Jira takes any address, and then shows an error in the gadget.
        let all = self.client.gadget_kinds()?;
        let there = all.iter().find(|json| is_it(json));
        let there = there.ok_or_else(|| refused("This site doesn't have this gadget."))?;
        let mut body = json!({"color": "blue", "position": position(at)});
        for name in ["moduleKey", "uri"] {
            if let Some(address) = there[name].as_str() {
                body[name] = json!(address);
                break;
            }
        }

        let ids = |all: &[Value]| all.iter().filter_map(|it| it["id"].as_u64()).collect();
        let now: Vec<u64> = ids(&self.client.gadgets(dashboard)?);
        let earlier = self.home.store(|store| store.before_adding(change))?;
        // Ours, and else whether there is a new one that someone changed.
        let find = |before: &[u64]| {
            let mut is_changed = false;
            for json in self.client.gadgets(dashboard)? {
                let id = json["id"].as_u64().filter(|id| !before.contains(id));
                let Some(id) = id.filter(|_| is_it(&json)) else {
                    continue;
                };
                let property = |name| self.client.gadget_property(dashboard, id, name);
                if json["color"] == "blue"
                    && property(OURS)?.is_none()
                    && property(JIRAS)?.is_none()
                {
                    return Ok((Some(json), false));
                }
                is_changed = true;
            }
            Ok::<_, ApiError>((None, is_changed))
        };
        let (found, is_changed) = match &earlier {
            Some(tried) => find(&tried.before)?,
            None => (None, false),
        };
        if let (None, Some(tried)) = (&found, &earlier) {
            let again_at = tried.at + MAY_STILL_COME;
            if Utc::now() < again_at {
                return Err(ChangeError::Unsure { again_at }.into());
            }
            // Ours that someone set up since, or one of someone else. Only a person can tell.
            if is_changed {
                return Err(refused(MAYBE_OURS).into());
            }
        }
        let made = match found {
            Some(found) => found,
            None => {
                // First, because Jirst can stop before the answer.
                let write = |tried: Option<&Tried>| {
                    self.home
                        .store(|store| store.set_before_adding(change, tried))
                };
                let mut tried = Tried {
                    at: Utc::now(),
                    before: now,
                };
                write(Some(&tried))?;
                let path = format!("{DASHBOARDS}/{dashboard}/gadget");
                match self.send(Method::POST, &path, Some(&body)) {
                    Ok(made) => made,
                    Err(failed) if failed.may_have_arrived => match find(&tried.before) {
                        Ok((Some(found), _)) => found,
                        _ => {
                            // The request itself can have taken a minute.
                            tried.at = Utc::now();
                            write(Some(&tried))?;
                            return Err(failed.into());
                        }
                    },
                    Err(failed) => {
                        write(None)?;
                        return Err(self.why(dashboard, failed.into()));
                    }
                }
            }
        };
        let made = made["id"].as_u64();
        self.refresh_gadgets(dashboard, made)?;
        Ok(made.map(|id| id.to_string()))
    }

    pub(super) fn change_gadget(&self, dashboard: &str, id: u64, body: &Value) -> Result<(), Stop> {
        if let Err(stop) = self.put(&gadget(dashboard, id), body) {
            return Err(self.why(dashboard, stop));
        }
        self.refresh_gadgets(dashboard, None)
    }

    pub(super) fn remove_gadget(&self, dashboard: &str, id: u64) -> Result<(), Stop> {
        if let Err(failed) = self.send(Method::DELETE, &gadget(dashboard, id), None) {
            // Someone else was first.
            let is_gone = matches!(failed.error, ApiError::Refused { status: 404, .. })
                && (self.client.gadgets(dashboard))
                    .is_ok_and(|all| all.iter().all(|it| it["id"] != id));
            if !is_gone {
                return Err(self.why(dashboard, failed.into()));
            }
        }
        self.home.store(|store| store.forget_waiting(id, true))?;
        self.refresh_gadgets(dashboard, None)
    }

    pub(super) fn set_up_gadget(
        &self,
        dashboard: &str,
        id: u64,
        setup: &Setup,
    ) -> Result<(), Stop> {
        let too_long = |config| {
            let value = stored_setup(setup, config);
            match value.to_string().chars().count() > LONGEST_SETUP {
                true => Err(refused("This is too long for Jira. Make the text shorter.")),
                false => Ok(value),
            }
        };
        too_long(None)?;
        let jiras = self.client.gadget_property(dashboard, id, JIRAS)?;
        let ours = too_long(jiras.as_ref())?;
        if let Err(stop) = self.put(&property(dashboard, id), &ours) {
            return Err(self.why(dashboard, stop));
        }
        self.save(RefKind::Dashboard, |store| {
            // Of a copy that someone set up before the copied setup went.
            store.forget_waiting(id, false)?;
            store.save_setup(dashboard, id, ours, jiras)
        })?;
        self.tell_about_gadgets(dashboard);
        // It can be about a board that isn't here yet.
        self.home.command(Command::Now);
        Ok(())
    }

    /// Jira doesn't say more than that a place isn't there. When the dashboard isn't as it is on
    /// the screen, that is why.
    fn why(&self, dashboard: &str, stop: Stop) -> Stop {
        let Stop::Jira(failed) = &stop else {
            return stop;
        };
        if !matches!(failed.error, ApiError::Refused { .. }) {
            return stop;
        }
        let Ok(now) = self.client.gadgets(dashboard) else {
            return stop;
        };
        let known = self.home.store(|store| store.raw_gadgets(dashboard));
        let Ok(Some(known)) = known else {
            return stop;
        };
        let mut places: Vec<_> = known.iter().map(RawGadget::place).collect();
        let now: Vec<_> = now.into_iter().map(RawGadget::new).collect();
        places.retain(|place| !now.iter().any(|it| it.place() == *place));
        if places.is_empty() && known.len() == now.len() {
            return stop;
        }
        match self.refresh_gadgets(dashboard, None) {
            Ok(()) => refused(SOMEONE_ELSE).into(),
            Err(stop) => stop,
        }
    }

    /// Every change moves other gadgets too.
    fn refresh_gadgets(&self, dashboard: &str, made: Option<u64>) -> Result<(), Stop> {
        self.save_fetched(
            RefKind::Dashboard,
            || self.client.gadgets(dashboard),
            |store, now| store.place_gadgets(dashboard, &now, made),
        )?;
        self.tell_about_gadgets(dashboard);
        Ok(())
    }

    fn tell_about_gadgets(&self, dashboard: &str) {
        self.home.event(SyncEvent::DashboardChanged {
            id: Some(dashboard.into()),
        });
    }
}
