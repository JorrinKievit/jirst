//! Sends every kind of edit to the test site and says what came of it. Prints no Jira content.
//!
//! Needs three work items of your own. The first two are in one space. The third has two comments of
//! yours: a restricted one and a reply to it. It goes through a proxy of its own, which can lose the
//! connection, so give it the address for that:
//!
//! HTTPS_PROXY=http://127.0.0.1:8899 JIRST_SITE=example JIRST_EMAIL=me@example.com \
//!     JIRST_TOKEN_FILE=token.txt JIRST_ITEMS=AB-1,AB-2,CD-1 \
//!     cargo run -p jirst-core --example send_edits
//!
//! With `JIRST_NEW=B45` it only makes new work items, with that label, in the space of the first one.
//! That space is company-managed. Delete them afterwards.
//!
//! With `JIRST_REST=1` it only makes and removes links, logged time, watchers, votes and shares.
//! With `JIRST_FILES=B43` it only sends files and pictures: to the first work item, to a new one in
//! its space with that label, and to the second one, which can be in another space.
//! With `JIRST_MOVES=B46` and `JIRST_SPRINTS=41,42` it moves every work item with that label in the
//! space of the first one, which is an epic there, to that sprint and back. The third is on the
//! team-managed board 18. Someone else moves one in between, with `scripts/test-jira.sh`.
//! With `JIRST_LIFE=1` it moves the first work item to the space and work type of the third and back,
//! archives it and restores it. It deletes nothing.

use std::{
    env,
    error::Error,
    fs,
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use chrono::{TimeDelta, Utc};
use jirst_core::{
    adf::from_markdown,
    api::Client,
    edits::{
        Change, EditState, FileFrom, Left, LinkEnd, MoveTo, NewItem, Person, Place, StatusRef,
        Step, TimeEntry, Transition, bring_along, new_id, new_key, new_mark,
    },
    files::Files,
    model::{Credentials, RefKind, Token, WorkItem},
    session::Session,
    site::SiteUrl,
    store::{DbKey, Store},
    sync::{Syncer, choose_spaces},
};
use serde_json::{Value, json};

/// Requests still arrive, and answers don't come back.
static LOSE_ANSWERS: AtomicBool = AtomicBool::new(false);
/// Nothing gets a connection.
static OFFLINE: AtomicBool = AtomicBool::new(false);

type Any = Box<dyn Error>;

struct Run {
    client: Client,
    syncer: Syncer,
    app: Store,
    key: String,
    id: u64,
}

fn main() -> Result<(), Any> {
    let proxy = env::var("HTTPS_PROXY")?;
    let listener = TcpListener::bind(proxy.trim_start_matches("http://"))?;
    std::thread::spawn(move || {
        for connection in listener.incoming().flatten() {
            std::thread::spawn(move || tunnel(connection));
        }
    });
    let items = env::var("JIRST_ITEMS")?;
    let items: Vec<&str> = items.split(',').collect();
    let [key, other, commented] = items[..] else {
        return Err("three work items".into());
    };
    let spaces = items.iter().filter_map(|key| key.split_once('-'));
    let spaces: Vec<String> = spaces.map(|(space, _)| space.into()).collect();

    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let client = Client::new(credentials.clone());
    let account = client.myself()?;
    let me = Person {
        id: account.account_id.clone(),
        name: account.display_name.clone(),
        email: None,
    };
    let dir = env::temp_dir().join(format!("jirst-send-edits-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let (path, db_key) = (dir.join("copy.db"), DbKey::random()?);
    let (events, _) = async_channel::unbounded();
    let mut syncer = Syncer::new(
        client.clone(),
        Store::open(&path, &db_key)?,
        account.clone(),
        events,
    );
    let session = Session {
        credentials,
        account,
        db_path: path.clone(),
        db_key: db_key.clone(),
    };
    syncer = syncer.with_files(Files::open(&session)?)?;
    let mut files = Files::open(&session)?;
    let mut app = Store::open(&path, &db_key)?;
    syncer.refresh_references()?;
    choose_spaces(&mut app, &spaces)?;
    syncer.first_copy(Utc::now)?;
    let id = |key| Ok::<_, Any>(app.work_item(key)?.ok_or("not copied")?.id);
    let (id, other, commented_id) = (id(key)?, id(other)?, id(commented)?);
    let key = key.to_string();
    let mut run = Run {
        client,
        syncer,
        app,
        key,
        id,
    };
    let label = env::var("JIRST_NEW").or(env::var("JIRST_FILES")).ok();
    let is_rest = env::var("JIRST_REST").is_ok();
    if let Ok(label) = env::var("JIRST_MOVES") {
        let result = run.moves(&label, commented_id);
        drop((run, files));
        fs::remove_dir_all(dir)?;
        return result;
    }
    if env::var("JIRST_LIFE").is_ok() {
        let result = run.life(commented_id);
        drop((run, files));
        fs::remove_dir_all(dir)?;
        return result;
    }
    let mut result = match &label {
        Some(label) if env::var("JIRST_FILES").is_ok() => run.files(label, other, &mut files),
        Some(label) => run.new_ones(label),
        None if is_rest => run.rest(&me, &[other, commented_id]),
        None => run.all(me, other),
    };
    drop(files);
    if result.is_ok() && label.is_none() && !is_rest {
        (run.id, run.key) = (commented_id, commented.into());
        result = run.comments();
    }
    drop(run);
    fs::remove_dir_all(dir)?;
    result
}

impl Run {
    fn all(&mut self, me: Person, other: u64) -> Result<(), Any> {
        let start = self.status()?;
        let active = self.find_move(|it| !it.has_form && it.to.id != start.id)?;
        self.add(self.move_to(&active, None)?)?;
        self.send("status", 0)?;

        // A transition to the status it already has.
        let again = self.find_move(|it| it.to.id == active.to.id)?;
        let action = Change::Action {
            transition: again.id,
            name: again.name,
            form: None,
        };
        self.add(action)?;
        self.send("action that keeps the status", 0)?;

        let now = self.assignee()?;
        for to in [None, Some(me)] {
            let from = self.assignee()?;
            self.add(Change::Assignee { from, to })?;
            self.send("assignee", 0)?;
        }
        println!("  was assigned before: {}", now.is_some());

        for place in [Place::After(other), Place::Before(other)] {
            let field = String::from("customfield_10019");
            let shown = String::from("0|x");
            self.add(Change::Rank {
                field,
                place,
                shown,
            })?;
            self.send("rank", 0)?;
            let (ours, theirs) = (self.rank(self.id)?, self.rank(other)?);
            println!("  {place:?}: sorts after the other: {}", ours > theirs);
        }
        let gone = Change::Rank {
            field: "customfield_10019".into(),
            place: Place::After(1),
            shown: "0|x".into(),
        };
        self.add(gone)?;
        self.send("rank next to something that doesn't exist", 0)?;
        self.discard()?;

        self.add(say("B16 new"))?;
        self.send("new comment", 0)?;
        self.delete_newest()?;
        self.trouble()?;
        self.conflict_and_form()
    }

    /// Moves many to a sprint and back, and the epic to another colour.
    fn moves(&mut self, label: &str, on_board: u64) -> Result<(), Any> {
        let sprints = env::var("JIRST_SPRINTS")?;
        let (one, two) = sprints.split_once(',').ok_or("two sprints")?;
        let sprint = |id: &str| -> Result<Value, Any> {
            let id: u64 = id.parse()?;
            Ok(json!({"id": id, "name": "B46", "state": "future"}))
        };
        let space = self.key.split('-').next().ok_or("no key")?.to_string();
        let mut items = self.app.work_items()?;
        items.retain(|it| {
            let labels = it.fields["labels"].as_array();
            it.space_key == space && labels.is_some_and(|all| all.contains(&json!(label)))
        });
        let is_subtask = |it: &WorkItem| it.fields["issuetype"]["subtask"] == true;
        let (subtasks, mut items): (Vec<_>, Vec<_>) = items.into_iter().partition(is_subtask);
        items.retain(|it| it.id != self.id);
        let ids: Vec<u64> = items.iter().map(|it| it.id).collect();
        println!("{} work items and {} sub-tasks", ids.len(), subtasks.len());
        let to_sprint = |from: Value, to: Value| Change::Field {
            field: "customfield_10020".into(),
            name: "Sprint".into(),
            from,
            to,
        };
        let step = |item, change| Step {
            item,
            change,
            after: Vec::new(),
        };
        let compare = |run: &Run| -> Result<(), Any> {
            let all: Vec<u64> = ids
                .iter()
                .copied()
                .chain(subtasks.iter().map(|it| it.id))
                .collect();
            let theirs = run.client.work_items(&all)?;
            let differ = theirs.iter().filter(|theirs| {
                let ours = run.app.work_item_in_jira(theirs.id).ok().flatten();
                ours.as_ref() != Some(theirs)
            });
            println!("  {} differ from Jira", differ.count());
            Ok(())
        };

        let there = |id| to_sprint(Value::Null, id);
        let drop: Vec<Step> = ids
            .iter()
            .map(|id| Ok(step(*id, there(sprint(one)?))))
            .collect::<Result<_, Any>>()?;
        self.app.add_chain(drop, Utc::now())?;
        let body = json!({"issues": [ids[3].to_string()]}).to_string();
        let path = format!("/rest/agile/1.0/sprint/{two}/issue");
        let other = std::process::Command::new("scripts/test-jira.sh")
            .args(["POST", &path, &body])
            .status()?;
        println!("someone else moved one: {}", other.success());
        self.send("all to a sprint", 0)?;
        self.discard()?;
        let theirs = self.client.work_items(&[ids[3]])?;
        self.app.save_work_items(&theirs)?;
        compare(self)?;

        let mut back = Vec::new();
        for (at, id) in ids.iter().enumerate() {
            let place = match at {
                0 => Place::Before(self.id),
                at => Place::After(ids[at - 1]),
            };
            let from = sprint(if at == 3 { two } else { one })?;
            back.push(step(*id, to_sprint(from, Value::Null)));
            back.push(step(
                *id,
                Change::Rank {
                    field: "customfield_10019".into(),
                    place,
                    shown: "0|x".into(),
                },
            ));
        }
        self.app.add_chain(back, Utc::now())?;
        self.send("back, in another order", 0)?;
        compare(self)?;
        let ranks: Vec<String> = ids
            .iter()
            .map(|id| self.rank(*id))
            .collect::<Result<_, _>>()?;
        println!("  in that order: {}", ranks.is_sorted());

        for colour in ["dark_teal", "orange"] {
            let change = self.app.epic_colour(self.id, colour)?.ok_or("no colour")?;
            println!("{change:?}");
            self.add(change)?;
            let done = Some(colour == "orange");
            self.add(Change::Epic { colour: None, done })?;
            self.send("colour and done", 0)?;
            println!(
                "  has it: {}",
                self.in_jira(self.id)?["customfield_10017"] == colour
            );
        }
        for on in [true, false] {
            let board = "18".into();
            let steps = vec![step(on_board, Change::OnBoard { board, on })];
            self.app.add_chain(steps, Utc::now())?;
            self.send("on a team-managed board and off", 0)?;
        }
        Ok(())
    }

    /// Moves with the sub-tasks and a comment that waits, archives and restores.
    fn life(&mut self, there: u64) -> Result<(), Any> {
        let place = |fields: &Value| MoveTo {
            space: fields["project"].clone(),
            work_type: fields["issuetype"].clone(),
            parent: None,
            statuses: Vec::new(),
            fields: Default::default(),
            task: None,
        };
        let back = place(&self.in_jira(self.id)?);
        let there = place(&self.in_jira(there)?);
        let comments = self.jira_comments()?.len();
        self.add(say("B44 goes along"))?;
        for (what, to, is_lost) in [("there", there, false), ("back, answer lost", back, true)] {
            self.add(Change::Move(to.clone()))?;
            let late = self.add(say("B44 late")).is_err();
            println!("no change while it moves: {late}");
            if is_lost {
                self.client.myself()?;
                LOSE_ANSWERS.store(true, Ordering::Relaxed);
                println!("sync: {:?}", self.syncer.send_edits(Utc::now()));
                LOSE_ANSWERS.store(false, Ordering::Relaxed);
            }
            for seconds in [0, 10, 20, 30] {
                self.send(what, seconds)?;
                if self.app.edits()?.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            let item = self.app.work_item_in_jira(self.id)?.ok_or("gone")?;
            self.key = item.key.clone();
            println!(
                "  in that space: {}",
                item.fields["project"]["id"] == to.space["id"]
            );
            println!("  equals Jira: {}", item.fields == self.in_jira(self.id)?);
            for subtask in item.fields["subtasks"].as_array().into_iter().flatten() {
                let key = subtask["key"].as_str().unwrap_or_default();
                println!("  sub-task is here: {}", self.app.work_item(key)?.is_some());
            }
        }
        println!("comments more: {}", self.jira_comments()?.len() - comments);
        for change in [Change::Archive, Change::Restore] {
            let what = format!("{change:?}");
            self.add(change)?;
            self.send(&what, 0)?;
            self.syncer.compare_ids()?;
            let ids = self.app.work_item_ids()?;
            println!(
                "  seen after a look at what is gone: {}",
                ids.contains(&self.id)
            );
        }
        Ok(())
    }

    fn rest(&mut self, me: &Person, others: &[u64]) -> Result<(), Any> {
        let kinds = self.app.references(RefKind::LinkType)?;
        println!("kinds of links: {}", kinds.len());
        let kind = kinds
            .into_iter()
            .find(|it| it.json["inward"] != it.json["outward"]);
        let kind = kind.ok_or("no kinds of links")?.json;
        for (id, outward) in others.iter().zip([true, false]) {
            let item = self.app.work_item_in_jira(*id)?.ok_or("gone")?;
            let shown = json!({"id": id.to_string(), "key": item.key, "fields": item.fields});
            let other = LinkEnd { id: *id, shown };
            self.add(Change::Link {
                kind: kind.clone(),
                outward,
                other: other.clone(),
            })?;
            self.send("link", 0)?;
            let side = if outward {
                "outwardIssue"
            } else {
                "inwardIssue"
            };
            let find = |all: &Value| {
                let mut all = all["issuelinks"].as_array().into_iter().flatten();
                let link = all.find(|it| it[side]["id"] == *id.to_string())?;
                Some(link["id"].as_str()?.to_string())
            };
            let link = find(&self.in_jira(self.id)?).ok_or("no link that way")?;
            let there = self.app.work_item_in_jira(*id)?.ok_or("gone")?;
            println!(
                "  the other one equals Jira: {}",
                there.fields == self.in_jira(*id)?
            );
            self.add(Change::Unlink {
                id: link,
                outward,
                kind: kind.clone(),
                other,
            })?;
            self.send("unlink", 0)?;
            println!("  gone: {}", find(&self.in_jira(self.id)?).is_none());
        }

        let long = format!("https://example.com/{}", "a".repeat(280));
        for title in ["B30 long", "B30 longer"] {
            self.add(Change::WebLink {
                id: None,
                url: long.clone(),
                title: title.into(),
            })?;
            self.send("web link", 0)?;
            println!("  web links: {}", self.app.web_links(self.id)?.len());
        }
        let link = self.app.web_links(self.id)?.pop().ok_or("no web link")?;
        self.add(Change::WebLink {
            id: Some(link.id),
            url: "https://example.com/b30".into(),
            title: "B30 other".into(),
        })?;
        self.send("another address", 0)?;
        self.add(Change::RemoveWebLink {
            id: link.id,
            url: link.url,
            title: link.title,
        })?;
        self.send("remove the web link", 0)?;
        println!("  web links: {}", self.app.web_links(self.id)?.len());

        for left in [Left::Auto, Left::Keep, Left::Set(7200)] {
            let note = Some(from_markdown("B30 logged"));
            self.log_time(entry(60, note, left))?;
            self.send(&format!("log time, {left:?}"), 0)?;
            let from = self.newest_entry()?;
            let to = entry(30, None, left);
            let id = from["id"].as_str().ok_or("no id")?.to_string();
            self.add(Change::EditTime { id, from, to })?;
            self.send("change it and remove the note", 0)?;
            self.remove_newest_entry(left)?;
        }
        let entries = self.entries()?.len();
        self.client.myself()?;
        LOSE_ANSWERS.store(true, Ordering::Relaxed);
        let lost = self.syncer_error(Change::LogTime(entry(60, None, Left::Auto)))?;
        println!("answer lost: sync says '{lost}'");
        self.states();
        LOSE_ANSWERS.store(false, Ordering::Relaxed);
        self.send("after the lost answer", 10)?;
        println!("  entries more: {}", self.entries()?.len() - entries);
        self.remove_newest_entry(Left::Auto)?;

        for on in [false, true] {
            let person = me.clone();
            self.add(Change::Watch { person, on })?;
            self.send(&format!("watch {on}"), 0)?;
        }
        for on in [true, false] {
            self.add(Change::Vote { on })?;
            self.send(&format!("vote {on}"), 0)?;
        }
        self.add(Change::Share {
            to: vec![me.clone()],
            note: "B30".into(),
        })?;
        self.send("share with yourself, which Jira refuses", 0)?;
        self.discard()
    }

    fn log_time(&mut self, entry: TimeEntry) -> Result<(), Any> {
        self.add(Change::LogTime(entry))
    }

    fn entries(&self) -> Result<Vec<Value>, Any> {
        let entries = self.in_jira(self.id)?["worklog"]["worklogs"]
            .as_array()
            .cloned();
        Ok(entries.unwrap_or_default())
    }

    fn newest_entry(&self) -> Result<Value, Any> {
        Ok(self.entries()?.pop().ok_or("no entries")?)
    }

    fn remove_newest_entry(&mut self, left: Left) -> Result<(), Any> {
        let from = self.newest_entry()?;
        let id = from["id"].as_str().ok_or("no id")?.to_string();
        self.add(Change::RemoveTime { id, from, left })?;
        self.send("remove the entry", 0)
    }

    fn new_ones(&mut self, label: &str) -> Result<(), Any> {
        OFFLINE.store(true, Ordering::Relaxed);
        let id = self.create(self.new_one(label, "offline")?)?;
        println!(
            "offline: sync says '{:?}'",
            self.syncer.send_edits(Utc::now())
        );
        self.states();
        OFFLINE.store(false, Ordering::Relaxed);
        self.new_send("back online", id, 130)?;

        self.client.myself()?;
        LOSE_ANSWERS.store(true, Ordering::Relaxed);
        let id = self.create(self.new_one(label, "answer lost")?)?;
        println!(
            "answer lost: sync says '{:?}'",
            self.syncer.send_edits(Utc::now())
        );
        self.states();
        LOSE_ANSWERS.store(false, Ordering::Relaxed);
        // Search needs a moment.
        std::thread::sleep(std::time::Duration::from_secs(5));
        self.new_send("after the lost answer", id, 10)?;

        let types = self.app.references(RefKind::WorkType)?;
        let is_epic = |json: &Value| json["hierarchyLevel"] == 1 && json["scope"].is_null();
        let epic_type = types.into_iter().find(|it| is_epic(&it.json));
        let mut epic = self.new_one(label, "epic")?;
        epic.work_type = epic_type.ok_or("no epics")?.json;
        let mut story = self.new_one(label, "below the epic")?;
        let (above, below) = (new_id(), new_id());
        let parent = json!({"id": above.to_string(), "key": new_key(above), "fields": {}});
        story.fields.insert("parent".into(), parent);
        let step = |item, change| Step {
            item,
            change,
            after: Vec::new(),
        };
        let steps = vec![
            step(above, Change::Create(epic)),
            step(below, Change::Create(story)),
            step(below, say("B45 before it was there")),
        ];
        self.app.add_chain(steps, Utc::now())?;
        self.new_send("a new parent", below, 0)?;

        for status in self.app.references(RefKind::Status)? {
            let name = format!("in status {}", status.id);
            let mut new = self.new_one(label, &name)?;
            (new.status, new.chosen) = (StatusRef::of(&status.json).ok_or("no status")?, true);
            let id = self.create(new)?;
            self.new_send(&name, id, 0)?;
            self.discard()?;
        }
        Ok(())
    }

    fn files(&mut self, label: &str, other: u64, files: &mut Files) -> Result<(), Any> {
        let mut add = |name: &str, bytes: &[u8], mark: Option<&str>| {
            Ok::<_, Any>(Change::AddFile {
                name: name.into(),
                size: bytes.len() as u64,
                from: FileFrom::Kept(files.keep(bytes)?),
                mark: mark.map(String::from),
            })
        };
        let before = self.file_count(self.id)?;
        // It has looked by the time this returns, so only the upload itself loses its answer.
        self.add(add("answer lost é, 日本;x?.txt", b"hello", None)?)?;
        self.syncer.send_edits(Utc::now())?;
        LOSE_ANSWERS.store(true, Ordering::Relaxed);
        self.wait_for_files(0);
        LOSE_ANSWERS.store(false, Ordering::Relaxed);
        println!("answer of an upload lost:");
        self.states();
        self.wait_for_files(10);
        println!("  files more: {}", self.file_count(self.id)? - before);

        let before = self.file_count(self.id)?;
        let large: Vec<u8> = (0..30_u32 << 20).map(|at| ((at * 31) >> 3) as u8).collect();
        self.add(add("cut off.bin", &large, None)?)?;
        self.syncer.send_edits(Utc::now())?;
        std::thread::sleep(std::time::Duration::from_millis(300));
        OFFLINE.store(true, Ordering::Relaxed);
        self.wait_for_files(0);
        println!("30 MB, cut off halfway:");
        self.states();
        OFFLINE.store(false, Ordering::Relaxed);
        println!("  files more: {}", self.file_count(self.id)? - before);
        let start = Instant::now();
        self.wait_for_files(130);
        println!("  sent again in {} ms", start.elapsed().as_millis());
        println!("  files more: {}", self.file_count(self.id)? - before);

        let marks = [new_mark(), new_mark(), new_mark()];
        let shot = |at: usize, name: &str| {
            let id = format!("jirst:{}", marks[at]);
            json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [{
                "type": "media",
                "attrs": {"type": "file", "id": id, "collection": "", "alt": name,
                    "width": 1, "height": 1},
            }]})
        };
        let text = |content: Vec<Value>| json!({"type": "doc", "version": 1, "content": content});
        let step = |item, change| Step {
            item,
            change,
            after: Vec::new(),
        };
        let body = text(vec![shot(0, "one.png"), shot(1, "two.png")]);
        let steps = vec![
            step(
                self.id,
                Change::AddComment {
                    body,
                    to_customer: false,
                    reply_to: None,
                },
            ),
            step(self.id, add("one.png", PIXEL, Some(&marks[0]))?),
            step(self.id, add("two.png", PIXEL, Some(&marks[1]))?),
        ];
        self.app.add_chain(steps, Utc::now())?;
        self.wait_for_files(0);
        println!("a comment with two pictures:");
        self.states();
        let comment = self.jira_comments()?.pop().ok_or("no comment")?;
        println!("  pictures in Jira: {}", pictures(&comment["body"]));

        let mut new = self.new_one(label, "with a picture")?;
        let description = text(vec![shot(2, "three.png")]);
        new.fields.insert("description".into(), description);
        let id = new_id();
        let steps = vec![
            step(id, Change::Create(new)),
            step(id, add("three.png", PIXEL, Some(&marks[2]))?),
        ];
        self.app.add_chain(steps, Utc::now())?;
        self.wait_for_files(0);
        println!("a new work item with a picture:");
        self.states();
        let made = self.app.work_items()?.into_iter().map(|item| item.id).max();
        let made = self.in_jira(made.ok_or("nothing made")?)?;
        println!("  pictures in Jira: {}", pictures(&made["description"]));

        let file = &made["attachment"][0];
        let file = file["id"].as_str().zip(file["filename"].as_str());
        let file = file.map(|(id, name)| (id.into(), name.into()));
        let (description, mut changes) = bring_along(&made["description"], &[file]);
        changes.push(Change::Field {
            field: "description".into(),
            name: "Description".into(),
            from: self.in_jira(other)?["description"].clone(),
            to: description,
        });
        let steps = changes.into_iter().map(|change| step(other, change));
        self.app.add_chain(steps.collect(), Utc::now())?;
        self.wait_for_files(0);
        println!("a description brought along to another space:");
        self.states();
        let there = self.in_jira(other)?;
        println!("  pictures in Jira: {}", pictures(&there["description"]));

        let all = self.in_jira(self.id)?["attachment"].take();
        let before = self.file_count(self.id)?;
        for file in all.as_array().into_iter().flatten().take(2) {
            self.add(Change::RemoveFile {
                id: file["id"].as_str().ok_or("no id")?.into(),
                name: String::new(),
            })?;
        }
        self.send("two files deleted", 0)?;
        println!("  files less: {}", before - self.file_count(self.id)?);
        Ok(())
    }

    fn file_count(&self, id: u64) -> Result<usize, Any> {
        let files = &self.in_jira(id)?["attachment"];
        Ok(files.as_array().map_or(0, Vec::len))
    }

    /// Sends as if this many seconds passed, until no file is on its way or can go.
    fn wait_for_files(&mut self, seconds: i64) {
        let start = Instant::now();
        loop {
            let now = Utc::now() + TimeDelta::seconds(seconds);
            if let Err(error) = self.syncer.send_edits(now) {
                println!("  sync says '{error}'");
            }
            let is_going = |state: &EditState| matches!(state, EditState::Sending);
            let mut edits = self.app.edits().into_iter().flatten();
            if !edits.any(|edit| is_going(&edit.state)) || start.elapsed().as_secs() > 90 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    fn new_one(&self, label: &str, summary: &str) -> Result<NewItem, Any> {
        let like = self.app.work_item_in_jira(self.id)?.ok_or("gone")?.fields;
        let fields = json!({"summary": format!("{label} {summary}"), "labels": [label]});
        Ok(NewItem {
            space: like["project"].clone(),
            work_type: like["issuetype"].clone(),
            fields: fields.as_object().cloned().unwrap_or_default(),
            status: StatusRef::of(&like["status"]).ok_or("no status")?,
            chosen: false,
        })
    }

    fn create(&mut self, new: NewItem) -> Result<u64, Any> {
        let id = new_id();
        self.app.add_edit(id, Change::Create(new), Utc::now())?;
        Ok(id)
    }

    fn new_send(&mut self, what: &str, id: u64, seconds: i64) -> Result<(), Any> {
        let start = Instant::now();
        let now = Utc::now() + TimeDelta::seconds(seconds);
        let result = self.syncer.send_edits(now);
        println!("{what}: {result:?} in {} ms", start.elapsed().as_millis());
        self.states();
        println!(
            "  still new: {}",
            self.app.work_item(&new_key(id))?.is_some()
        );
        Ok(())
    }

    fn comments(&mut self) -> Result<(), Any> {
        for comment in self.jira_comments()? {
            let id = comment["id"].as_str().ok_or("no id")?.to_string();
            self.add(Change::EditComment {
                id: id.clone(),
                from: comment["body"].clone(),
                // Another text than the last time, or there is nothing to send.
                to: from_markdown(&format!("B16 edited at {}", Utc::now())),
                to_customer: false,
            })?;
            self.send("edit a comment", 0)?;
            let after = self.jira_comments()?;
            let after = after.iter().find(|it| it["id"] == *id).ok_or("gone")?;
            let was = !comment["visibility"].is_null();
            let same = comment["visibility"] == after["visibility"];
            println!("  was restricted: {was}, restriction is the same: {same}");
        }
        Ok(())
    }

    /// Everything that can go wrong with the connection.
    fn trouble(&mut self) -> Result<(), Any> {
        let before = self.jira_comments()?.len();
        OFFLINE.store(true, Ordering::Relaxed);
        // The connection that is still open ends here too.
        let fresh = self.syncer_error(say("B16 offline"))?;
        println!("offline: sync says '{fresh}'");
        self.states();
        OFFLINE.store(false, Ordering::Relaxed);
        self.send("back online", 130)?;
        println!("  comments more: {}", self.jira_comments()?.len() - before);
        self.delete_newest()?;

        self.client.myself()?;
        LOSE_ANSWERS.store(true, Ordering::Relaxed);
        let lost = self.syncer_error(say("B16 answer lost"))?;
        println!("answer lost: sync says '{lost}'");
        self.states();
        LOSE_ANSWERS.store(false, Ordering::Relaxed);
        self.send("after the lost answer", 10)?;
        println!("  comments more: {}", self.jira_comments()?.len() - before);
        self.delete_newest()
    }

    fn conflict_and_form(&mut self) -> Result<(), Any> {
        let now = self.status()?;
        let to = self.find_move(|it| !it.has_form && it.to.id != now.id)?;
        let mut change = self.move_to(&to, None)?;
        // As if someone else moved it in the meantime.
        if let Change::Status { from, .. } = &mut change {
            from.id = "1".into();
        }
        self.add(change)?;
        self.send("status that someone else changed", 0)?;
        let id = self.app.edits()?[0].id;
        self.app.retry_edit(id, None)?;
        self.send("keep mine", 0)?;

        let done = self.find_move(|it| it.has_form)?;
        self.add(self.move_to(&done, None)?)?;
        self.send("a move with a form, without answers", 0)?;
        let id = self.app.edits()?[0].id;
        self.app.retry_edit(id, Some(json!({})))?;
        self.send("with an empty form", 0)?;
        let form = json!({"resolution": {"id": "10000"}});
        let id = self.app.edits()?[0].id;
        self.app.retry_edit(id, Some(form))?;
        self.send("with a resolution", 0)?;
        println!(
            "  in the status it leads to: {}",
            self.status()?.id == done.to.id
        );

        let back = self.find_move(|it| !it.has_form)?;
        let change = self.move_to(&back, None)?;
        let comment = Some(Change::AddComment {
            body: from_markdown("B16 with a move"),
            to_customer: false,
            reply_to: None,
        });
        self.app.add_move(self.id, change, comment, Utc::now())?;
        self.send("a move with a comment", 0)?;
        self.delete_newest()
    }

    fn add(&mut self, change: Change) -> Result<(), Any> {
        Ok(self.app.add_edit(self.id, change, Utc::now())?)
    }

    /// Sends as if this many seconds passed, and says what is left.
    fn send(&mut self, what: &str, seconds: i64) -> Result<(), Any> {
        let start = Instant::now();
        let result = self
            .syncer
            .send_edits(Utc::now() + TimeDelta::seconds(seconds));
        println!("{what}: {result:?} in {} ms", start.elapsed().as_millis());
        self.states();
        // What we show has to be what Jira has.
        if self.app.edits()?.is_empty() {
            let jira = self.client.work_items(&[self.id])?.pop();
            let (ours, theirs) = (self.app.work_item(&self.key)?, jira);
            let fields = |item: Option<WorkItem>| {
                let fields = item.and_then(|item| item.fields.as_object().cloned());
                fields.unwrap_or_default()
            };
            println!("  equal to Jira: {}", ours == theirs);
            let (ours, theirs) = (fields(ours), fields(theirs));
            for field in ours.keys().chain(theirs.keys()) {
                if ours.get(field) != theirs.get(field) {
                    println!("    except {field}");
                }
            }
        }
        Ok(())
    }

    fn syncer_error(&mut self, change: Change) -> Result<String, Any> {
        self.add(change)?;
        Ok(match self.syncer.send_edits(Utc::now()) {
            Ok(()) => "nothing".into(),
            Err(error) => error.to_string(),
        })
    }

    fn states(&self) {
        for edit in self.app.edits().into_iter().flatten() {
            let maybe = edit.may_have_arrived;
            println!("  {edit:?}, may have arrived: {maybe}");
        }
    }

    fn discard(&mut self) -> Result<(), Any> {
        for edit in self.app.edits()? {
            self.app.discard_edit(edit.id)?;
        }
        Ok(())
    }

    fn delete_newest(&mut self) -> Result<(), Any> {
        let newest = self.jira_comments()?.pop().ok_or("no comments")?;
        self.add(Change::DeleteComment {
            id: newest["id"].as_str().ok_or("no id")?.into(),
            from: newest["body"].clone(),
        })?;
        self.send("delete the comment", 0)
    }

    fn jira_comments(&self) -> Result<Vec<Value>, Any> {
        let item = self.in_jira(self.id)?;
        let comments = item["comment"]["comments"].as_array();
        Ok(comments.cloned().unwrap_or_default())
    }

    fn in_jira(&self, id: u64) -> Result<Value, Any> {
        let item = self.client.work_items(&[id])?.pop().ok_or("gone")?;
        Ok(item.fields)
    }

    fn rank(&self, id: u64) -> Result<String, Any> {
        let rank = &self.in_jira(id)?["customfield_10019"];
        Ok(rank.as_str().ok_or("no rank")?.into())
    }

    fn status(&self) -> Result<StatusRef, Any> {
        StatusRef::of(&self.in_jira(self.id)?["status"]).ok_or_else(|| "no status".into())
    }

    fn assignee(&self) -> Result<Option<Person>, Any> {
        Ok(Person::of(&self.in_jira(self.id)?["assignee"]))
    }

    fn move_to(&self, to: &Transition, form: Option<Value>) -> Result<Change, Any> {
        Ok(Change::Status {
            from: self.status()?,
            to: to.to.clone(),
            transition: to.id.clone(),
            form,
        })
    }

    fn find_move(&self, wanted: impl Fn(&Transition) -> bool) -> Result<Transition, Any> {
        let found = self.client.transitions(self.id)?.into_iter().find(wanted);
        found.ok_or_else(|| "no such move".into())
    }
}

fn say(text: &str) -> Change {
    Change::AddComment {
        body: from_markdown(text),
        to_customer: false,
        reply_to: None,
    }
}

fn entry(minutes: i64, note: Option<Value>, left: Left) -> TimeEntry {
    TimeEntry {
        seconds: minutes * 60,
        started: Utc::now().fixed_offset(),
        note,
        left,
    }
}

/// A picture of one pixel.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// How many real pictures a text has.
fn pictures(text: &Value) -> usize {
    text.to_string().matches("\"type\":\"media\"").count()
}

/// Passes on one connection, unless it has to go wrong.
fn tunnel(mut client: TcpStream) -> Option<()> {
    if OFFLINE.load(Ordering::Relaxed) {
        return None;
    }
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        client.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).ok()?;
    let mut site = TcpStream::connect(head.split(' ').nth(1)?).ok()?;
    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").ok()?;
    let (mut from, mut to) = (client.try_clone().ok()?, site.try_clone().ok()?);
    std::thread::spawn(move || {
        let mut buffer = [0; 16 * 1024];
        while let Ok(read @ 1..) = from.read(&mut buffer)
            && !OFFLINE.load(Ordering::Relaxed)
            && to.write_all(&buffer[..read]).is_ok()
        {}
        let _ = to.shutdown(Shutdown::Both);
        let _ = from.shutdown(Shutdown::Both);
    });
    let mut buffer = [0; 16 * 1024];
    loop {
        let read = site.read(&mut buffer).ok().filter(|read| *read > 0);
        let lost = LOSE_ANSWERS.load(Ordering::Relaxed) || OFFLINE.load(Ordering::Relaxed);
        let passed = read
            .filter(|_| !lost)
            .map(|read| client.write_all(&buffer[..read]));
        if !matches!(passed, Some(Ok(()))) {
            let _ = client.shutdown(Shutdown::Both);
            return None;
        }
    }
}
