//! What the epics and versions next to the backlog do.

use gpui_kit::{Context, Window};
use jirst_core::{
    backlog::SidePanel,
    edits::{Change, Step},
    forms::Purpose,
    jql::Names,
    model::WorkItem,
    search,
};
use serde_json::{Map, Value, json};

use crate::{
    board::{GroupEvent, card::shown_key},
    create::{Start, id_of},
    screens::Screen,
    shell::{Shell, thousands},
};

const VERSIONS: &str = "fixVersions";
/// More keys than this aren't named.
const FEW: usize = 5;

/// Such as "AB-1 and AB-2", or "7 work items".
fn who(items: &[&WorkItem]) -> String {
    let keys: Vec<_> = items.iter().map(|it| shown_key(&it.key)).collect();
    match keys.as_slice() {
        [] => String::new(),
        [key] => key.to_string(),
        [all @ .., last] if keys.len() <= FEW => format!("{} and {last}", all.join(", ")),
        _ => format!("{} work items", thousands(items.len() as u64)),
    }
}

fn step(item: u64, change: Change) -> Step {
    Step {
        item,
        change,
        after: Vec::new(),
    }
}

fn space_of(item: &WorkItem) -> &str {
    let space = &item.fields["project"]["id"];
    space.as_str().unwrap_or_default()
}

impl Shell {
    pub(crate) fn act_on_group(
        &mut self,
        event: GroupEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            GroupEvent::PutIn {
                items,
                side: SidePanel::Epics,
                group,
            } => self.put_in_epic(&items, group.and_then(|id| id.parse().ok()), cx),
            GroupEvent::PutIn { items, group, .. } => {
                self.put_in_version(&items, group.as_deref(), cx);
            }
            GroupEvent::CreateIn {
                side: SidePanel::Epics,
                group,
            } => self.create_in_epic(&group, window, cx),
            GroupEvent::CreateIn { group, .. } => self.create_in_version(&group, window, cx),
            GroupEvent::CreateEpic { space, name } => self.create_epic(space, name, window, cx),
            GroupEvent::Colour { epic, colour } => self.colour_epic(epic, colour, cx),
            GroupEvent::Finish(epic) => self.finish_epic(epic, cx),
            GroupEvent::CreateVersion(space) => self.create_version(&space, window, cx),
            GroupEvent::Report(report, about) => {
                if let Some(to) = self.report_about(report, about) {
                    self.go(to, window, cx);
                }
            }
            GroupEvent::OpenVersion { space, version } => {
                let to = Screen::Releases {
                    space,
                    board: self.current_board().map(String::from),
                    version: Some(version),
                };
                self.go(to, window, cx);
            }
        }
    }

    /// Gives work items this parent, or none.
    fn put_in_epic(&mut self, items: &[u64], epic: Option<u64>, cx: &mut Context<Self>) {
        let epic = match epic.map(|id| self.item(self.id_now(id))) {
            Some(Some(epic)) => Some(epic),
            // It went away while someone was dragging.
            Some(None) => return self.say("This epic is gone".into(), cx),
            None => None,
        };
        let all = self.allowed(items, |may| may.edit, cx);
        let levels = self.levels();
        let level = |item: &WorkItem| {
            let kind = item.fields["issuetype"]["id"].as_str().unwrap_or_default();
            levels.get(kind).copied().unwrap_or(0)
        };
        let (subtasks, all): (Vec<_>, Vec<_>) = all.iter().partition(|it| level(it) < 0);
        // Epics can be rows too, and what is above them. Those have parents of another kind.
        let (above, all): (Vec<_>, Vec<_>) = all.into_iter().partition(|it| level(it) > 0);
        let (all, others): (Vec<_>, Vec<_>) = {
            let store = self.copy.store.borrow();
            let shares = store.as_ref();
            let shares = shares.and_then(|store| search::shares_parents(store).ok());
            let takes = |item: &&WorkItem| match (&epic, &shares) {
                (Some(epic), Some(shares)) => shares(space_of(item), space_of(epic)),
                _ => true,
            };
            all.into_iter().partition(takes)
        };
        let mut stay = Vec::new();
        if !others.is_empty() {
            stay.push(format!(
                "{} can't go there. The epics of a team-managed space are only for that space",
                who(&others)
            ));
        }
        if !subtasks.is_empty() {
            stay.push(match subtasks.len() {
                1 => format!("{} is a sub-task, and stays in its parent", who(&subtasks)),
                _ => format!("{} are sub-tasks, and stay in their parent", who(&subtasks)),
            });
        }
        if !above.is_empty() {
            stay.push(match above.len() {
                1 => format!("{} can't be in an epic, so it stays as it is", who(&above)),
                _ => format!(
                    "{} can't be in an epic, so they stay as they are",
                    who(&above)
                ),
            });
        }
        let to = epic.as_ref().map(|epic| self.end_of(epic).shown);
        let to = to.unwrap_or_default();
        let all = all.into_iter();
        let moving = all.filter(|it| id_of(&it.fields["parent"]) != id_of(&to));
        let steps = moving.map(|item| {
            let change = Change::Field {
                field: "parent".into(),
                name: "Parent".into(),
                from: item.fields["parent"].clone(),
                to: to.clone(),
            };
            step(item.id, change)
        });
        let steps = steps.collect();
        self.save_all(steps, cx);
        if !stay.is_empty() {
            self.say(stay.join(". "), cx);
        }
    }

    /// Adds this version to work items next to the ones they have, or takes all of them away.
    fn put_in_version(&mut self, items: &[u64], version: Option<&str>, cx: &mut Context<Self>) {
        let area = self.board_area.read(cx);
        let field = area
            .names()
            .map_or("Fix versions", |names| Names::field_name(names, VERSIONS));
        let field = field.to_string();
        let found = version.map(|id| self.version(id));
        let version = match found {
            Some(None) => return self.say("This version is gone".into(), cx),
            found => found.flatten(),
        };
        let all = self.allowed(items, |may| may.edit, cx);
        let has_space = |item: &&WorkItem| {
            let space = version.as_ref().map(|(_, space, _)| space);
            space.is_none_or(|space| *space == *space_of(item))
        };
        let (all, others): (Vec<_>, Vec<_>) = all.iter().partition(has_space);
        let steps = all.into_iter().filter_map(|item| {
            let now = item.fields[VERSIONS].as_array().cloned();
            let now = now.unwrap_or_default();
            let (add, remove) = match &version {
                Some((json, ..)) => {
                    let has_it = now.iter().any(|it| it["id"] == json["id"]);
                    (Vec::from_iter((!has_it).then(|| json.clone())), Vec::new())
                }
                None => (Vec::new(), now),
            };
            if add.is_empty() && remove.is_empty() {
                return None;
            }
            let change = Change::Items {
                field: VERSIONS.into(),
                name: field.clone(),
                add,
                remove,
            };
            Some(step(item.id, change))
        });
        let steps = steps.collect();
        self.save_all(steps, cx);
        if !others.is_empty()
            && let Some((json, space, _)) = &version
        {
            let name = json["name"].as_str().unwrap_or_default();
            let space = self.space(space).map_or("another space", |it| &it.name);
            let text = format!(
                "{} can't go in {name}, because that is a version of {space}",
                who(&others)
            );
            self.say(text, cx);
        }
    }

    /// A version as a work item has it, the id of its space, and what Jira says about it.
    fn version(&self, id: &str) -> Option<(Value, String, Value)> {
        let store = self.copy.store.borrow();
        let all = store
            .as_ref()?
            .references(jirst_core::model::RefKind::Version);
        let version = all.ok()?.into_iter().find(|it| it.id == id)?;
        let space = version.json["projectId"].to_string();
        let shown = json!({"id": version.id, "name": version.name});
        Some((shown, space.trim_matches('"').into(), version.json))
    }

    fn create_in_epic(&mut self, epic: &str, window: &mut Window, cx: &mut Context<Self>) {
        let epic = epic.parse().ok().and_then(|id| self.item(self.id_now(id)));
        let Some(epic) = epic else { return };
        let start = Start {
            space: Some(space_of(&epic).into()),
            // Not an epic, although that can be the last thing someone made.
            work_type: self.types_below(&epic).map(|(_, last)| last),
            fields: Map::from_iter([("parent".to_string(), self.end_of(&epic).shown)]),
            ..Start::default()
        };
        self.create_or_say(start, window, cx);
    }

    fn create_in_version(&mut self, version: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((version, space, _)) = self.version(version) else {
            return;
        };
        let start = Start {
            space: Some(space),
            fields: Map::from_iter([(VERSIONS.to_string(), json!([version]))]),
            ..Start::default()
        };
        self.create_or_say(start, window, cx);
    }

    /// Makes an epic with only a name, or opens the dialog when it needs more than that.
    fn create_epic(
        &mut self,
        space: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = self.board_area.read(cx);
        let kind = {
            let store = self.copy.store.borrow();
            let types = store
                .as_ref()
                .and_then(|store| store.create_types(&space).ok()?);
            let is_epic = |id: &str| {
                let kind = area.names().and_then(|names| names.work_type(id));
                kind.is_some_and(|kind| kind.is_epic)
            };
            types.and_then(|all| all.into_iter().find(|it| is_epic(&it.id)))
        };
        let mut fields = area.wanted_by_filter(&space, kind.as_ref(), &self.me());
        fields.insert("summary".into(), json!(name));
        let form = kind.as_ref().and_then(|kind| {
            let store = self.copy.store.borrow();
            let form = store.as_ref()?.form(&space, &kind.id, Purpose::Create);
            form.ok()?
        });
        let asks = |id: &str| form.is_some_and(|form| form.fields.iter().any(|it| it.id == id));
        // Older company-managed spaces ask for this one too, and Jira refuses it anywhere else.
        if let Some(field) = area
            .names()
            .and_then(Names::epic_name_field)
            .filter(|it| asks(it))
        {
            fields.insert(field.into(), json!(name));
        }
        let Some(made) = self.make(space, kind, fields, None, window, cx) else {
            return;
        };
        self.board_area.update(cx, |area, cx| {
            area.epic_is_made(made.is_none(), window, cx);
        });
        let area = self.board_area.read(cx);
        if let Some(id) = made.filter(|id| !area.shows_epic(*id)) {
            let why = match (area.has_epics_as_rows(), area.is_filtered()) {
                (false, _) => Some("The filter of this board leaves it out"),
                (true, true) => Some("Your filters on this board hide it"),
                // It can be in a column that isn't in the backlog.
                (true, false) => None,
            };
            self.say_created(id, why.map(String::from), cx);
        }
    }

    pub(crate) fn colour_epic(&mut self, epic: u64, colour: &str, cx: &mut Context<Self>) {
        let epic = self.id_now(epic);
        let change = {
            let store = self.copy.store.borrow();
            let change = store.as_ref().map(|store| store.epic_colour(epic, colour));
            change.and_then(|it| it.ok().flatten())
        };
        match change {
            Some(change) => drop(self.edit(epic, change, cx)),
            None => self.say("This epic can't have a colour".into(), cx),
        }
    }

    /// Only "Epic Status" says so. The status of the epic and its work stay as they are.
    fn finish_epic(&mut self, epic: u64, cx: &mut Context<Self>) {
        let Some(item) = self.item(self.id_now(epic)) else {
            return;
        };
        let mark = |done| Change::Epic {
            colour: None,
            done: Some(done),
        };
        if !self.edit(epic, mark(true), cx) {
            return;
        }
        let summary = item.fields["summary"].as_str().unwrap_or_default();
        let said = format!("{summary} is marked as done");
        let undo = move |shell: &mut Shell, cx: &mut Context<Shell>| {
            shell.edit(epic, mark(false), cx);
        };
        self.say_with_undo("undo-finish", said, undo, cx);
    }
}
