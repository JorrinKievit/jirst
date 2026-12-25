//! Makes each change to sprints, versions, components, filters, columns and boards once on the
//! test site, and undoes it. Prints no Jira content. Run it from the root of the repo:
//!
//! JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt \
//!     JIRST_LABEL=B73 JIRST_BOARD=10 JIRST_SPACE=10010 \
//!     cargo run -p jirst-core --example change_site
//!
//! The board has to do sprints, and in the space you have to be an admin. A version can't be
//! deleted from here, so the one it makes stays, archived, and the next run uses another name.

use std::{env, error::Error, fs};

use chrono::{TimeDelta, Utc};
use jirst_core::{
    api::Client,
    ask::{Ask, Questions},
    edits::Person,
    model::{Credentials, RefKind, Token},
    site::SiteUrl,
    site_changes::{
        BoardForm, BoardFrom, ChangeError, ComponentForm, DefaultAssignee, FilterForm, RelatedWork,
        Share, SiteChange, SprintForm, VersionForm,
    },
    store::{DbKey, Store},
    sync::{SyncHandle, Syncer},
};
use serde_json::Value;

type Any = Box<dyn Error>;

struct Run {
    ask: Ask,
    app: Store,
    failed: usize,
}

fn main() -> Result<(), Any> {
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let (label, board, space) = (
        env::var("JIRST_LABEL")?,
        env::var("JIRST_BOARD")?,
        env::var("JIRST_SPACE")?,
    );
    let client = Client::new(credentials);
    let account = client.myself()?;
    let me = Person {
        id: account.account_id.clone(),
        name: String::new(),
        email: None,
    };
    let dir = env::temp_dir().join(format!("jirst-change-site-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let (path, key) = (dir.join("copy.db"), DbKey::random()?);
    let (events, _received) = async_channel::unbounded();
    let syncer = Syncer::new(client, Store::open(&path, &key)?, account, events);
    // Only for its changes. What sync itself does isn't looked at.
    let handle = SyncHandle::start(syncer);
    let mut run = Run {
        ask: handle.ask(),
        app: Store::open(&path, &key)?,
        failed: 0,
    };
    let result = run.all(&label, &board, &space, me);
    let failed = run.failed;
    drop(run);
    handle.stop();
    fs::remove_dir_all(dir)?;
    result?;
    match failed {
        0 => Ok(()),
        failed => Err(format!("{failed} went wrong").into()),
    }
}

impl Run {
    fn change(&mut self, what: &str, change: &SiteChange) -> Option<String> {
        let result = self.ask.change(change);
        let text = match &result {
            Ok(_) => "ok".into(),
            Err(ChangeError::Refused { fields, .. }) => format!("refused, {} fields", fields.len()),
            Err(error) => error.to_string(),
        };
        println!("{what}: {text}");
        self.failed += usize::from(result.is_err());
        result.ok().flatten()
    }

    fn json(&self, kind: RefKind, id: &str) -> Result<Value, Any> {
        let mut all = self.app.references(kind)?.into_iter();
        let one = all.find(|it| it.id == id).ok_or("not in the lists")?;
        Ok(one.json)
    }

    fn check(&mut self, what: &str, right: bool) {
        println!("  {what}: {}", if right { "right" } else { "WRONG" });
        self.failed += usize::from(!right);
    }

    fn all(&mut self, label: &str, board: &str, space: &str, me: Person) -> Result<(), Any> {
        self.sprints(label, board)?;
        self.versions(label, space, &me)?;
        self.components(label, space, &me)?;
        self.filters_and_boards(label, space, me)
    }

    fn sprints(&mut self, label: &str, board: &str) -> Result<(), Any> {
        let form = |name: &str| SprintForm {
            name: format!("{label} {name}"),
            goal: "Goal".into(),
            start: Some(Utc::now()),
            end: Some(Utc::now() + TimeDelta::days(14)),
        };
        let mut made = Vec::new();
        for name in ["a", "b", "c"] {
            let (board, sprint) = (board.into(), form(name));
            let create = SiteChange::CreateSprint { board, sprint };
            made.extend(self.change("create sprint", &create));
        }
        let ids: Vec<u64> = made.iter().filter_map(|id| id.parse().ok()).collect();
        let [a, b, c] = ids[..] else {
            return Err(format!("delete the sprints {ids:?}").into());
        };
        let from = SprintForm::of(&self.json(RefKind::Sprint, &made[1])?);
        let mut to = from.clone();
        (to.goal, to.end) = ("Other".into(), None);
        self.change(
            "edit sprint",
            &SiteChange::EditSprint {
                id: b,
                from,
                to: to.clone(),
            },
        );
        let now = SprintForm::of(&self.json(RefKind::Sprint, &made[1])?);
        self.check("goal and no end", now == to);
        self.change(
            "move sprint",
            &SiteChange::MoveSprint {
                board: board.into(),
                id: c,
                swaps: vec![b, a],
            },
        );
        let order = self.app.references_in_order(RefKind::Sprint)?;
        let order: Vec<u64> = order.iter().filter_map(|it| it.id.parse().ok()).collect();
        let order: Vec<u64> = order.into_iter().filter(|id| ids.contains(id)).collect();
        self.check("order", order == [c, a, b]);
        let from = SprintForm::of(&self.json(RefKind::Sprint, &made[0])?);
        let to = from.clone();
        self.change("start sprint", &SiteChange::StartSprint { id: a, from, to });
        let active = self.json(RefKind::Sprint, &made[0])?["state"] == "active";
        self.check("active", active);
        println!("delete the sprints {ids:?}");
        Ok(())
    }

    fn versions(&mut self, label: &str, space: &str, me: &Person) -> Result<(), Any> {
        let today = Utc::now().date_naive();
        let form = VersionForm {
            name: format!("{label} {}", Utc::now().timestamp()),
            description: "Text".into(),
            start: Some(today),
            release: today.succ_opt(),
            driver: Some(me.clone()),
        };
        let (kind, space) = (RefKind::Version, space.to_string());
        let version = form.clone();
        let create = SiteChange::CreateVersion { space, version };
        let id = self.change("create version", &create).ok_or("no version")?;
        let from = VersionForm::of(&self.json(kind, &id)?);
        self.check(
            "driver",
            from.driver.as_ref().is_some_and(|it| it.id == me.id),
        );
        let mut to = from.clone();
        (to.description, to.start, to.release) = (String::new(), None, None);
        let edit = SiteChange::EditVersion {
            id: id.clone(),
            from,
            to: to.clone(),
        };
        self.change("edit version", &edit);
        let now = VersionForm::of(&self.json(kind, &id)?);
        self.check("no text and dates", now == to);
        let after = None;
        self.change(
            "move version",
            &SiteChange::MoveVersion {
                id: id.clone(),
                after,
            },
        );
        self.change("unrelease", &SiteChange::Unrelease { id: id.clone() });

        let mut work = RelatedWork {
            id: None,
            category: "Design".into(),
            title: label.into(),
            url: "https://example.com".into(),
        };
        let version = id.clone();
        let add = SiteChange::AddRelatedWork {
            version: version.clone(),
            work: work.clone(),
        };
        work.id = self.change("add related work", &add);
        work.title = "Other".into();
        let link = work.id.clone().ok_or("no related work")?;
        let edit = SiteChange::EditRelatedWork {
            version: version.clone(),
            work,
        };
        self.change("edit related work", &edit);
        let remove = SiteChange::RemoveRelatedWork { version, id: link };
        self.change("remove related work", &remove);
        self.change("remove it again", &remove);
        let on = true;
        self.change(
            "archive",
            &SiteChange::ArchiveVersion { id: id.clone(), on },
        );
        println!("delete the version {id}");
        Ok(())
    }

    fn components(&mut self, label: &str, space: &str, me: &Person) -> Result<(), Any> {
        let component = ComponentForm {
            name: format!("{label} {}", Utc::now().timestamp()),
            description: "Text".into(),
            lead: Some(me.clone()),
            assignee: DefaultAssignee::Lead,
        };
        let space = space.to_string();
        let create = SiteChange::CreateComponent { space, component };
        let id = self.change("create component", &create);
        let id = id.ok_or("no component")?;
        let from = ComponentForm::of(&self.json(RefKind::Component, &id)?);
        let mut to = from.clone();
        (to.lead, to.assignee, to.description) = (None, DefaultAssignee::Nobody, String::new());
        let edit = SiteChange::EditComponent {
            id: id.clone(),
            from,
            to: to.clone(),
        };
        self.change("edit component", &edit);
        let now = ComponentForm::of(&self.json(RefKind::Component, &id)?);
        self.check("no lead", now == to);
        println!("delete the component {id}");
        Ok(())
    }

    fn filters_and_boards(&mut self, label: &str, space: &str, me: Person) -> Result<(), Any> {
        let name = format!("{label} {}", Utc::now().timestamp());
        let filter = FilterForm {
            name: name.clone(),
            description: String::new(),
            jql: format!("project = {space} ORDER BY Rank ASC"),
            viewers: Vec::new(),
            editors: Vec::new(),
        };
        let kind = RefKind::Filter;
        let id = self.change("create filter", &SiteChange::CreateFilter(filter));
        let id = id.ok_or("no filter")?;
        let from = FilterForm::of(&self.json(kind, &id)?);
        let mut to = from.clone();
        to.description = "Text".into();
        to.viewers = vec![
            Share::Space { id: space.into() },
            Share::Person { id: me.id.clone() },
        ];
        let edit = SiteChange::EditFilter {
            id: id.clone(),
            from,
            to,
        };
        self.change("edit filter", &edit);
        let now = FilterForm::of(&self.json(kind, &id)?);
        self.check(
            "shares",
            now.viewers.len() == 2 && now.description == "Text",
        );
        for on in [true, false] {
            self.change("star", &SiteChange::StarFilter { id: id.clone(), on });
            let stars = self.json(kind, &id)?["favourite"] == on;
            self.check("star", stars);
        }
        for columns in [Some(vec!["summary".into()]), None, None] {
            let columns = SiteChange::FilterColumns {
                id: id.clone(),
                columns,
            };
            self.change("columns of the filter", &columns);
        }
        // As they are, so nothing gets lost.
        let mine = self.ask.columns(None)?.fields;
        self.change("my columns", &SiteChange::MyColumns(mine));
        let to = me.id;
        self.change(
            "give filter",
            &SiteChange::GiveFilter { id: id.clone(), to },
        );

        let from_filter = BoardFrom::Filter(id.clone());
        let ids = vec![space.to_string()];
        let from_spaces = BoardFrom::Spaces { ids, filter: None };
        for (from, place) in [(from_filter, Some(space.to_string())), (from_spaces, None)] {
            let board = BoardForm {
                name: name.clone(),
                scrum: false,
                from,
                space: place,
            };
            let made = self.change("create board", &SiteChange::CreateBoard(board));
            let made = made.ok_or("no board")?;
            self.json(RefKind::Board, &made)?;
            self.change("delete board", &SiteChange::DeleteBoard { id: made });
        }
        let filters = self.app.references(kind)?;
        for filter in filters.iter().filter(|it| it.name.ends_with(&name)) {
            let id = filter.id.clone();
            self.change("delete filter", &SiteChange::DeleteFilter { id });
        }
        self.change("delete it again", &SiteChange::DeleteFilter { id });
        Ok(())
    }
}
