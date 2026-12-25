//! Changes every field that a form of the test site has, and back again, and says what came of
//! it. Prints no Jira content. Run it from the root of the repo, with work items of your own:
//!
//! JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt \
//!     JIRST_ITEMS=AB-1,CD-1 cargo run -p jirst-core --example send_fields

use std::{env, error::Error, fs, process::Command, time::Instant};

use chrono::Utc;
use jirst_core::{
    adf::from_markdown,
    api::Client,
    ask::{Among, Ask, FieldKind, FormField, Questions},
    edits::{Change, EditState},
    facts::Named,
    model::{Account, Credentials, RefKind, Token},
    site::SiteUrl,
    store::{DbKey, Store},
    sync::{SyncHandle, Syncer, choose_spaces},
};
use serde_json::{Value, json};

type Any = Box<dyn Error>;

struct Run {
    client: Client,
    account: Account,
    ask: Ask,
    syncer: Syncer,
    app: Store,
}

fn main() -> Result<(), Any> {
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let client = Client::new(credentials);
    let account = client.myself()?;
    let items = env::var("JIRST_ITEMS")?;
    let items: Vec<&str> = items.split(',').collect();
    let spaces = items.iter().filter_map(|key| key.split_once('-'));
    let spaces: Vec<String> = spaces.map(|(space, _)| space.into()).collect();

    let dir = env::temp_dir().join(format!("jirst-send-fields-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let (path, key) = (dir.join("copy.db"), DbKey::random()?);
    let syncer = |path: &std::path::Path| -> Result<Syncer, Any> {
        let (events, _) = async_channel::unbounded();
        let store = Store::open(path, &key)?;
        Ok(Syncer::new(client.clone(), store, account.clone(), events))
    };
    // Only for its questions, so it has a copy of its own.
    let handle = SyncHandle::start(syncer(&dir.join("other.db"))?);
    let ask = handle.ask();
    handle.stop();
    let mut syncer = syncer(&path)?;
    let mut app = Store::open(&path, &key)?;
    syncer.refresh_references()?;
    choose_spaces(&mut app, &spaces)?;
    syncer.first_copy(Utc::now)?;
    println!("work time: {:?}", app.work_time()?);
    let mut run = Run {
        client: client.clone(),
        account: account.clone(),
        ask,
        syncer,
        app,
    };
    let result = items.iter().try_for_each(|key| run.all(key));
    drop(run);
    fs::remove_dir_all(dir)?;
    result
}

impl Run {
    fn all(&mut self, key: &str) -> Result<(), Any> {
        let item = self.app.work_item(key)?.ok_or("not copied")?;
        let (id, space) = (item.id, item.fields["project"]["id"].clone());
        let space = space.as_str().ok_or("no space")?;
        println!("== {key}");
        self.questions(id, key, space)?;
        for field in self.ask.edit_form(id)? {
            let now = self.app.work_item(key)?.ok_or("gone")?.fields[&field.id].clone();
            let Some(to) = self.value(&field, &now, space)? else {
                println!("{}: left alone", field.id);
                continue;
            };
            let list = to.is_array() && field.operations.iter().any(|it| it == "add");
            let change = |from: &Value, to: &Value| match list {
                true => Change::Items {
                    field: field.id.clone(),
                    name: field.name.clone(),
                    add: to.as_array().cloned().unwrap_or_default(),
                    remove: from.as_array().cloned().unwrap_or_default(),
                },
                false => Change::Field {
                    field: field.id.clone(),
                    name: field.name.clone(),
                    from: from.clone(),
                    to: to.clone(),
                },
            };
            self.send(id, key, &field.id, change(&now, &to))?;
            if list && field.kind == FieldKind::Labels {
                self.label_in_between(id, key, &field.id)?;
            }
            // From what Jira made of it.
            let from = self.app.work_item(key)?.ok_or("gone")?.fields[&field.id].clone();
            self.send(id, key, &field.id, change(&from, &now))?;
        }
        self.estimate(id, key)
    }

    fn questions(&mut self, id: u64, key: &str, space: &str) -> Result<(), Any> {
        let ask = &self.ask;
        let types = ask.work_types(space)?;
        let mut fields = Vec::new();
        for work_type in &types {
            fields.push(ask.create_form(space, &work_type.id)?.len());
        }
        println!("{} work types, with {fields:?} fields", types.len());
        let statuses = ask.statuses(space)?;
        let statuses: Vec<_> = statuses.iter().map(|(_, all)| all.len()).collect();
        println!("statuses per work type: {statuses:?}");
        println!("{:?}", ask.may(space)?);
        let sprints = ask.sprints(space)?;
        println!(
            "sprints: {}, labels: {}, groups: {}, levels: {}",
            sprints.len(),
            ask.labels("b")?.len(),
            ask.groups("jira")?.len(),
            ask.levels()?.len()
        );
        let space_key = key.split_once('-').ok_or("no key")?.0;
        for among in [Among::Item(key), Among::Space(space_key)] {
            let (assignable, seeing) = (ask.assignable(among, "")?, ask.mentionable(among, "j")?);
            println!("assignable: {}, seeing: {}", assignable.len(), seeing.len());
        }
        let unknown = ask.edit_form(id)?.into_iter();
        let unknown = unknown.filter(|field| field.kind == FieldKind::Unknown);
        println!("unknown: {:?}", unknown.collect::<Vec<_>>());
        Ok(())
    }

    /// Something else than it has now. `None` for what can't be tried here.
    fn value(&self, field: &FormField, now: &Value, space: &str) -> Result<Option<Value>, Any> {
        let one_of = |all: &[Named]| {
            let other = all.iter().find(|it| now["id"] != *it.id);
            other.map(|it| json!({"id": it.id, "name": it.name}))
        };
        let several = |all: &[Named]| one_of(all).map(|one| json!([one]));
        let me = json!({"accountId": self.account.account_id, "displayName": "me"});
        Ok(match &field.kind {
            FieldKind::Choice(all) | FieldKind::Security(all) => one_of(all),
            FieldKind::Choices(all) | FieldKind::Versions(all) | FieldKind::Components(all) => {
                several(all)
            }
            FieldKind::Cascade(all) => all
                .iter()
                .find_map(|(one, below)| Some((one, below.first()?)))
                .map(|(one, below)| json!({"id": one.id, "value": one.name, "child": {"id": below.id, "value": below.name}})),
            FieldKind::Person if now.is_null() => Some(me),
            FieldKind::People => Some(json!([me])),
            FieldKind::Group | FieldKind::Groups => {
                let group = self.ask.groups("jira")?.remove(0);
                let group = json!({"groupId": group.id, "name": group.name});
                Some(match field.kind {
                    FieldKind::Group => group,
                    _ => json!([group]),
                })
            }
            FieldKind::Text => Some(json!(format!("B26 at {}", Utc::now().timestamp()))),
            FieldKind::LongText => Some(from_markdown("B26 **bold**\n\n- one\n- two")),
            FieldKind::Number => Some(json!(2.5)),
            FieldKind::Date => Some(json!("2027-01-02")),
            FieldKind::DateTime => Some(json!("2027-01-02T10:00:00.000+0000")),
            FieldKind::Labels => Some(json!(["B26-ours"])),
            FieldKind::Url => Some(json!("https://example.com/b26")),
            FieldKind::Time => Some(json!(5400)),
            FieldKind::Sprint => {
                let sprints = self.ask.sprints(space)?;
                sprints.iter().find(|it| !it.active).map(|it| it.json())
            }
            _ => None,
        })
    }

    /// Someone else adds a label while ours waits.
    fn label_in_between(&mut self, id: u64, key: &str, field: &str) -> Result<(), Any> {
        let labels = |add: &str, remove: &str| Change::Items {
            field: field.into(),
            name: "Labels".into(),
            add: vec![json!(add)],
            remove: vec![json!(remove)],
        };
        self.app
            .add_edit(id, labels("B26-more", "B26-ours"), Utc::now())?;
        let body = json!({"update": {field: [{"add": "B26-theirs"}]}}).to_string();
        let path = format!("/rest/api/3/issue/{key}");
        let done = Command::new("scripts/test-jira.sh")
            .args(["PUT", &path, &body])
            .status()?;
        println!("  someone else: {done}");
        self.syncer.send_edits(Utc::now())?;
        let shown = self.app.work_item(key)?.ok_or("gone")?.fields[field].clone();
        let has = |label: &str| {
            shown
                .as_array()
                .is_some_and(|all| all.contains(&json!(label)))
        };
        println!(
            "  ours: {}, theirs: {}, removed: {}",
            has("B26-more"),
            has("B26-theirs"),
            !has("B26-ours")
        );
        Ok(())
    }

    fn estimate(&mut self, id: u64, key: &str) -> Result<(), Any> {
        for board in self.app.references(RefKind::Board)? {
            let space = key.split_once('-').map(|(space, _)| space);
            if board.json["location"]["projectKey"].as_str() != space {
                continue;
            }
            self.syncer.refresh_board(&board.id)?;
            let settings = self.app.board_settings(&board.id)?.ok_or("no settings")?;
            println!("board {}: estimate in {:?}", board.id, settings.estimate);
            let Some(field) = settings.estimate else {
                continue;
            };
            let now = self.app.work_item(key)?.ok_or("gone")?.fields[&field].as_f64();
            let estimate = |from, to| Change::Estimate {
                board: board.id.clone(),
                field: field.clone(),
                from,
                to,
            };
            self.send(id, key, "estimate", estimate(now, Some(6.5)))?;
            // Jira doesn't show it on every work type.
            self.send(id, key, "estimate", estimate(Some(6.5), now))?;
        }
        Ok(())
    }

    fn send(&mut self, id: u64, key: &str, what: &str, change: Change) -> Result<(), Any> {
        let start = Instant::now();
        self.app.add_edit(id, change, Utc::now())?;
        self.syncer.send_edits(Utc::now())?;
        let took = start.elapsed().as_millis();
        for edit in self.app.edits()? {
            let state = match &edit.state {
                EditState::Refused { reason } => reason.clone(),
                state => format!("{state:?}"),
            };
            println!("{what}: NOT DONE, {state}");
            self.app.discard_edit(edit.id)?;
        }
        let jira = self.client.work_items(&[id])?.pop();
        let same = self.app.work_item(key)? == jira;
        println!("{what}: {took} ms, equal to Jira: {same}");
        Ok(())
    }
}
