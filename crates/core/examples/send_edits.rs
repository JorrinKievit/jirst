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
    edits::{Change, NewItem, Person, Place, StatusRef, Step, Transition, new_id, new_key},
    model::{Credentials, RefKind, Token, WorkItem},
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
    let client = Client::new(credentials);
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
        account,
        events,
    );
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
    let label = env::var("JIRST_NEW").ok();
    let mut result = match &label {
        Some(label) => run.new_ones(label),
        None => run.all(me, other),
    };
    if result.is_ok() && label.is_none() {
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
        let comment = Some(from_markdown("B16 with a move"));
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
    }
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
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Both);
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
