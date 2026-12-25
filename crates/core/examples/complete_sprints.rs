//! Completes sprints on the test site and releases work, also when Jirst stops or the connection
//! goes away halfway, and says whether the work items ended up where they should. Prints no Jira
//! content. Run it from the root of the repo, with three open work items of your own in one space
//! that are in no sprint:
//!
//! HTTPS_PROXY=http://127.0.0.1:18947 \
//! JIRST_SITE=example JIRST_EMAIL=me@example.com JIRST_TOKEN_FILE=token.txt \
//!     JIRST_LABEL=B47 JIRST_BOARD=10 JIRST_SPACE=AB JIRST_DONE=10004 JIRST_ITEMS=1,2,3 \
//!     cargo run -p jirst-core --example complete_sprints
//!
//! `JIRST_PART=releases` leaves the sprints out. It is that proxy itself, to cut the connection at the right moment. `JIRST_DONE` is the status
//! of the last column. It deletes the sprints and components that it makes. The versions stay when
//! this account can't delete them.

use std::{
    env,
    error::Error,
    fs,
    io::{Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use chrono::Utc;
use jirst_core::{
    api::Client,
    ask::Questions,
    edits::Change,
    model::{Account, Credentials, RefKind, Token},
    site::SiteUrl,
    site_changes::{
        ChangeError, ComponentForm, DefaultAssignee, OpenWork, SiteChange, SprintForm, VersionForm,
    },
    store::{DbKey, Store},
    sync::{SyncEvent, SyncHandle, Syncer, choose_spaces},
};
use serde_json::{Value, json};

type Any = Box<dyn Error>;

/// Loses the first answer after which Jira gives this text for this path, and all that follow.
static CUT_WHEN: Mutex<Option<(String, String)>> = Mutex::new(None);
static IS_DOWN: AtomicBool = AtomicBool::new(false);

fn main() -> Result<(), Any> {
    let proxy = TcpListener::bind("127.0.0.1:18947")?;
    std::thread::spawn(move || {
        for client in proxy.incoming().flatten() {
            std::thread::spawn(move || drop(pass_on(client)));
        }
    });
    let credentials = Credentials {
        site: SiteUrl::parse(&env::var("JIRST_SITE")?)?,
        email: env::var("JIRST_EMAIL")?,
        token: Token::new(fs::read_to_string(env::var("JIRST_TOKEN_FILE")?)?),
    };
    let client = Client::new(credentials);
    let account = client.myself()?;
    let items = env::var("JIRST_ITEMS")?;
    let items: Vec<u64> = items.split(',').map(str::parse).collect::<Result<_, _>>()?;
    let dir = env::temp_dir().join(format!("jirst-complete-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut run = Run {
        path: dir.join("copy.db"),
        key: DbKey::random()?,
        client,
        account,
        label: env::var("JIRST_LABEL")?,
        board: env::var("JIRST_BOARD")?,
        done: env::var("JIRST_DONE")?,
        items,
        made: Vec::new(),
        failed: 0,
    };
    let result = run.all(&env::var("JIRST_SPACE")?);
    cut_when(None);
    IS_DOWN.store(false, Ordering::Relaxed);
    for sprint in std::mem::take(&mut run.made) {
        // Whatever went wrong.
        let _ = run.jira("DELETE", &format!("/rest/agile/1.0/sprint/{sprint}"));
    }
    fs::remove_dir_all(dir)?;
    result?;
    match run.failed {
        0 => Ok(()),
        failed => Err(format!("{failed} went wrong").into()),
    }
}

fn cut_when(when: Option<(&str, &str)>) {
    let mut cut = CUT_WHEN.lock().expect("the proxy crashed");
    *cut = when.map(|(path, text)| (path.into(), text.into()));
}

/// Asks the site without the proxy.
fn jira(method: &str, path: &str) -> Result<String, Any> {
    let answer = std::process::Command::new("scripts/test-jira.sh")
        .args([method, path])
        .env_remove("HTTPS_PROXY")
        .output()?;
    Ok(String::from_utf8(answer.stdout)?)
}

/// One connection through the proxy.
fn pass_on(mut client: TcpStream) -> Result<(), Any> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        client.read_exact(&mut byte)?;
        head.push(byte[0]);
    }
    if IS_DOWN.load(Ordering::Relaxed) {
        return Ok(client.shutdown(Shutdown::Both)?);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let address = head.split(' ').nth(1).unwrap_or_default();
    let mut site = TcpStream::connect(address)?;
    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n")?;
    let (mut from_client, mut to_site) = (client.try_clone()?, site.try_clone()?);
    // Whether the next part is the start of an answer. A look for every part takes too long.
    let asked = Arc::new(AtomicBool::new(false));
    let asking = asked.clone();
    std::thread::spawn(move || {
        let mut part = [0; 16 * 1024];
        while let Ok(size @ 1..) = from_client.read(&mut part) {
            asking.store(true, Ordering::Relaxed);
            if to_site.write_all(&part[..size]).is_err() {
                break;
            }
        }
        let _ = to_site.shutdown(Shutdown::Both);
    });
    let mut part = [0; 16 * 1024];
    loop {
        let size = site.read(&mut part)?;
        // Held during the look, or another connection could go down after this is over.
        let mut cut = CUT_WHEN.lock().expect("the proxy crashed");
        if asked.swap(false, Ordering::Relaxed)
            && let Some((path, text)) = &*cut
            && jira("GET", path)?.contains(text)
        {
            *cut = None;
            IS_DOWN.store(true, Ordering::Relaxed);
        }
        drop(cut);
        if size == 0 || IS_DOWN.load(Ordering::Relaxed) {
            return Ok(client.shutdown(Shutdown::Both)?);
        }
        client.write_all(&part[..size])?;
    }
}

struct Run {
    path: std::path::PathBuf,
    key: DbKey,
    client: Client,
    account: Account,
    label: String,
    board: String,
    done: String,
    items: Vec<u64>,
    /// The sprints to delete at the end.
    made: Vec<String>,
    failed: usize,
}

/// Jirst with a copy of the space, and sync running.
struct Jirst {
    handle: SyncHandle,
    events: async_channel::Receiver<SyncEvent>,
    app: Store,
}

impl Jirst {
    /// Waits until sync is done with what it has to do.
    fn settle(&self) {
        let (started, mut quiet) = (Instant::now(), Instant::now());
        while quiet.elapsed() < Duration::from_secs(2) && started.elapsed().as_secs() < 40 {
            if self.events.try_recv().is_ok() {
                quiet = Instant::now();
            } else {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    fn wait_until_finished(&self) -> Result<(), Any> {
        let started = Instant::now();
        while !(self.app.unfinished()?.is_empty() && self.app.edits()?.is_empty()) {
            if started.elapsed() > Duration::from_secs(60) {
                let (rows, edits) = (self.app.unfinished()?, self.app.edits()?);
                let stuck = rows.iter().filter(|row| row.stuck.is_some()).count();
                println!("  {} left, {stuck} stuck, edits {edits:?}", rows.len());
                return Err("it didn't finish".into());
            }
            while let Ok(event) = self.events.try_recv() {
                let at = started.elapsed().as_millis();
                match event {
                    SyncEvent::Waiting { .. } => println!("  {at} ms: Jira wants us to wait"),
                    SyncEvent::Offline => println!("  {at} ms: offline"),
                    SyncEvent::Failed { reason } => println!("  {at} ms: {reason}"),
                    _ => {}
                }
            }
            self.handle.send(jirst_core::sync::Command::Now);
            std::thread::sleep(Duration::from_secs(1));
        }
        println!("  finished after {} ms", started.elapsed().as_millis());
        Ok(())
    }
}

impl Run {
    fn check(&mut self, what: &str, right: bool) {
        println!("  {what}: {}", if right { "right" } else { "WRONG" });
        self.failed += usize::from(!right);
    }

    /// Not through the proxy.
    fn jira(&self, method: &str, path: &str) -> Result<Value, Any> {
        Ok(serde_json::from_str(&jira(method, path)?).unwrap_or_default())
    }

    fn open(&self) -> Result<Jirst, Any> {
        let store = Store::open(&self.path, &self.key)?;
        let (sender, events) = async_channel::unbounded();
        let syncer = Syncer::new(self.client.clone(), store, self.account.clone(), sender);
        let jirst = Jirst {
            handle: SyncHandle::start(syncer),
            events,
            app: Store::open(&self.path, &self.key)?,
        };
        jirst.settle();
        Ok(jirst)
    }

    fn form(&self, name: &str) -> SprintForm {
        SprintForm {
            name: format!("{} {name}", self.label),
            goal: "Goal".into(),
            start: Some(Utc::now()),
            end: Some(Utc::now() + chrono::TimeDelta::days(14)),
        }
    }

    fn create(&mut self, jirst: &Jirst, name: &str) -> Result<u64, Any> {
        let (board, sprint) = (self.board.clone(), self.form(name));
        let create = SiteChange::CreateSprint { board, sprint };
        let id = jirst.handle.ask().change(&create)?.ok_or("no sprint")?;
        self.made.push(id.clone());
        Ok(id.parse()?)
    }

    fn start(&self, jirst: &Jirst, id: u64) -> Result<(), Any> {
        let sprints = jirst.app.references(RefKind::Sprint)?;
        let sprint = sprints.iter().find(|it| it.id == id.to_string());
        let from = SprintForm::of(&sprint.ok_or("no sprint")?.json);
        let to = from.clone();
        let start = SiteChange::StartSprint { id, from, to };
        jirst.handle.ask().change(&start)?;
        Ok(())
    }

    fn complete(&self, id: u64, to: OpenWork) -> SiteChange {
        SiteChange::CompleteSprint {
            id,
            board: self.board.clone(),
            last: vec![self.done.clone()],
            open: self.items.clone(),
            to,
        }
    }

    /// Whether Jira has every work item in this open sprint.
    fn are_in(&self, sprint: u64) -> Result<bool, Any> {
        let mut found = 0;
        for item in self.client.work_items(&self.items)? {
            let fields = item.fields.as_object().ok_or("no fields")?;
            let is_it = |it: &Value| it["id"] == sprint && it["state"] != "closed";
            let mut all = fields.values().filter_map(Value::as_array).flatten();
            found += usize::from(all.any(is_it));
        }
        Ok(found == self.items.len())
    }

    fn named(&self, name: &str) -> Result<Vec<u64>, Any> {
        let path = format!(
            "/rest/agile/1.0/board/{}/sprint?state=active,future",
            self.board
        );
        let all = self.jira("GET", &path)?;
        let name = format!("{} {name}", self.label);
        let all = all["values"].as_array().cloned().unwrap_or_default();
        let ours = all.iter().filter(|it| it["name"] == name);
        Ok(ours.filter_map(|it| it["id"].as_u64()).collect())
    }

    fn all(&mut self, space: &str) -> Result<(), Any> {
        let mut store = Store::open(&self.path, &self.key)?;
        let spaces = self.client.references(RefKind::Space)?;
        store.replace_references(RefKind::Space, &spaces)?;
        choose_spaces(&mut store, &[space.to_string()])?;
        let of_name = |it: &&jirst_core::model::Reference| it.json["key"] == space;
        let space_id = spaces.iter().find(of_name).ok_or("no space")?.id.clone();
        drop(store);
        let mut jirst = self.open()?;

        if env::var("JIRST_PART").is_ok_and(|part| part == "releases") {
            self.releases(&jirst, &space_id)?;
            jirst.handle.stop();
            return Ok(());
        }
        println!("edits first, and then to a new sprint");
        let first = self.create(&jirst, "one")?;
        self.start(&jirst, first)?;
        let fields = jirst.app.references(RefKind::Field)?;
        let is_sprint = |it: &&jirst_core::model::Reference| {
            let custom = it.json["schema"]["custom"].as_str();
            custom.is_some_and(|custom| custom.ends_with(":gh-sprint"))
        };
        let field = fields.iter().find(is_sprint).ok_or("no field")?;
        for item in &self.items {
            let to = json!({"id": first, "name": "one", "state": "active"});
            let change = Change::Field {
                field: field.id.clone(),
                name: field.name.clone(),
                from: Value::Null,
                to,
            };
            jirst.app.add_edit(*item, change, Utc::now())?;
        }
        let started = Instant::now();
        let change = self.complete(first, OpenWork::New(self.form("two")));
        let second = jirst.handle.ask().change(&change)?.ok_or("no sprint")?;
        println!("  took {} ms", started.elapsed().as_millis());
        self.made.push(second.clone());
        let second: u64 = second.parse()?;
        jirst.wait_until_finished()?;
        let right = self.are_in(second)?;
        self.check("in the new one", right);
        let again = jirst.handle.ask().change(&change);
        self.check(
            "not twice",
            matches!(again, Err(ChangeError::Refused { .. })),
        );

        println!("Jirst stops right after closing");
        let third = self.create(&jirst, "three")?;
        self.start(&jirst, second)?;
        let (ask, change) = (
            jirst.handle.ask(),
            self.complete(second, OpenWork::Sprint(third)),
        );
        let working = std::thread::spawn(move || ask.change(&change).is_err());
        let path = format!("/rest/agile/1.0/sprint/{second}");
        while self.jira("GET", &path)?["state"] != "closed" {}
        jirst.handle.stop();
        let was_stopped = working.join().map_err(|_| "it crashed")?;
        println!("  stopped in time: {was_stopped}");
        jirst = self.open()?;
        jirst.wait_until_finished()?;
        let right = self.are_in(third)?;
        self.check("in the next one", right);

        println!("the answer to closing is lost, and the connection too");
        self.start(&jirst, third)?;
        jirst.settle();
        let change = self.complete(third, OpenWork::New(self.form("four")));
        let path = format!("/rest/agile/1.0/sprint/{third}");
        cut_when(Some((&path, "\"state\":\"closed\"")));
        let result = jirst.handle.ask().change(&change);
        self.check("offline", matches!(result, Err(ChangeError::Offline)));
        let is_closed = self.jira("GET", &path)?["state"] == "closed";
        self.check("closed", is_closed);
        self.check("written down", jirst.app.unfinished()?.len() == 1);
        IS_DOWN.store(false, Ordering::Relaxed);
        jirst.wait_until_finished()?;
        let fourth = self.named("four")?;
        self.made.extend(fourth.iter().map(u64::to_string));
        self.check("one new sprint", fourth.len() == 1);
        let right = self.are_in(*fourth.first().ok_or("no sprint")?)?;
        self.check("in that one", right);

        println!("the answer to making a sprint is lost");
        jirst.settle();
        let (board, sprint) = (self.board.clone(), self.form("five"));
        let path = format!("/rest/agile/1.0/board/{board}/sprint?state=active,future");
        cut_when(Some((&path, &sprint.name)));
        let create = SiteChange::CreateSprint { board, sprint };
        let result = jirst.handle.ask().change(&create);
        self.check("offline", matches!(result, Err(ChangeError::Offline)));
        IS_DOWN.store(false, Ordering::Relaxed);
        let id = jirst.handle.ask().change(&create)?.ok_or("no sprint")?;
        let made = self.named("five")?;
        self.made.extend(made.iter().map(u64::to_string));
        self.check("one", made.len() == 1 && made[0].to_string() == id);
        let id = made[0];
        jirst
            .handle
            .ask()
            .change(&SiteChange::DeleteSprint { id })?;
        let left = self.named("five")?;
        self.check("deleted", left.is_empty());

        self.releases(&jirst, &space_id)?;
        jirst.handle.stop();
        Ok(())
    }

    fn versions_of(&self, field: &str) -> Result<Vec<Vec<Value>>, Any> {
        let items = self.client.work_items(&self.items)?;
        let ids = |item: &jirst_core::model::WorkItem| {
            let all = item.fields[field].as_array().cloned().unwrap_or_default();
            all.iter().map(|it| it["id"].clone()).collect()
        };
        Ok(items.iter().map(ids).collect())
    }

    fn releases(&mut self, jirst: &Jirst, space: &str) -> Result<(), Any> {
        println!("release finished work");
        let ask = jirst.handle.ask();
        let today = Utc::now().date_naive();
        let label = self.label.clone();
        let version = |name: &str| VersionForm {
            name: format!("{label} {name} {}", Utc::now().timestamp()),
            ..VersionForm::default()
        };
        let form = format!("/rest/api/3/issue/{}/editmeta", self.items[0]);
        if !jira("GET", &form)?.contains("\"fixVersions\"") {
            println!("  work items have no versions here, so only deleting one");
            let create = SiteChange::CreateVersion {
                space: space.into(),
                version: version("next"),
            };
            let id = ask.change(&create)?.ok_or("no version")?;
            let path = format!("/rest/api/3/version/{id}");
            ask.change(&SiteChange::DeleteVersion {
                id,
                fix_to: None,
                affects_to: None,
            })?;
            let is_gone = self.jira("GET", &path)?["id"].is_null();
            self.check("gone", is_gone);
            return Ok(());
        }
        let release = SiteChange::ReleaseFinished {
            space: space.into(),
            version: version("done"),
            items: self.items.clone(),
            date: today,
        };
        let done = ask.change(&release)?.ok_or("no version")?;
        jirst.wait_until_finished()?;
        let on_all = self.versions_of("fixVersions")?;
        self.check("on all", on_all.iter().all(|it| it.contains(&json!(done))));
        let state = |run: &Run, id: &str| run.jira("GET", &format!("/rest/api/3/version/{id}"));
        let now = state(self, &done)?;
        self.check(
            "released",
            now["released"] == true && now["releaseDate"] == today.to_string(),
        );

        println!("release with open work");
        let create = |name| SiteChange::CreateVersion {
            space: space.into(),
            version: version(name),
        };
        let next = ask.change(&create("next"))?.ok_or("no version")?;
        ask.change(&SiteChange::Unrelease { id: done.clone() })?;
        let release = SiteChange::Release {
            id: done.clone(),
            date: today,
            open_to: Some(next.clone()),
        };
        ask.change(&release)?;
        let now = self.versions_of("fixVersions")?;
        let is_moved = |it: &Vec<Value>| it.contains(&json!(next)) && !it.contains(&json!(done));
        self.check("moved", now.iter().all(is_moved));

        println!("delete");
        jirst.settle();
        let delete = |id: &str, fix_to: Option<&str>| SiteChange::DeleteVersion {
            id: id.into(),
            fix_to: fix_to.map(String::from),
            affects_to: None,
        };
        match ask.change(&delete(&next, Some(&done))) {
            Ok(_) => {
                let now = self.versions_of("fixVersions")?;
                self.check("swapped", now.iter().all(|it| *it == [json!(done)]));
                jirst.settle();
                ask.change(&delete(&done, None))?;
                let now = self.versions_of("fixVersions")?;
                self.check("gone", now.iter().all(Vec::is_empty));
            }
            Err(error) => {
                println!("  this account can't delete versions {next} and {done}: {error}")
            }
        }

        let component = |name: &str| SiteChange::CreateComponent {
            space: space.into(),
            component: ComponentForm {
                name: version(name).name,
                description: String::new(),
                lead: None,
                assignee: DefaultAssignee::Nobody,
            },
        };
        let one = ask.change(&component("one"))?.ok_or("no component")?;
        let two = ask.change(&component("two"))?.ok_or("no component")?;
        let mut app = Store::open(&self.path, &self.key)?;
        for item in &self.items {
            let change = Change::Items {
                field: "components".into(),
                name: "Components".into(),
                add: vec![json!({"id": one, "name": "one"})],
                remove: Vec::new(),
            };
            app.add_edit(*item, change, Utc::now())?;
        }
        ask.change(&SiteChange::DeleteComponent {
            id: one,
            move_to: Some(two.clone()),
        })?;
        let now = self.versions_of("components")?;
        self.check("other component", now.iter().all(|it| *it == [json!(two)]));
        ask.change(&SiteChange::DeleteComponent {
            id: two,
            move_to: None,
        })?;
        Ok(())
    }
}
