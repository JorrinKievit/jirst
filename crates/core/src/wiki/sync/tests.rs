use std::{path::PathBuf, sync::mpsc::Sender};

use async_channel::Receiver as Events;
use chrono::Utc;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{
    fake_wiki::{ACCOUNT_ID, FakeWiki, OTHER_ID, Plan as License, Trouble, doc},
    wiki::{Layer, LayerKind, Life, Lock, Space, Text},
};

pub(in crate::wiki) struct Setup {
    pub wiki: FakeWiki,
    pub space: u64,
    pub syncer: WikiSyncer,
    events: Events<SyncEvent>,
    commands: Sender<WikiCommand>,
    path: PathBuf,
    key: DbKey,
    _dir: TempDir,
}

fn account() -> Account {
    Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam".into(),
    }
}

fn syncer(
    wiki: &FakeWiki,
    path: &Path,
    key: &DbKey,
) -> (WikiSyncer, Events<SyncEvent>, Sender<WikiCommand>) {
    let (commands, receiver) = mpsc::channel();
    let (sender, events) = async_channel::unbounded();
    let site = WikiAsk::new(wiki.client(), &account());
    let way = Way::new(site, sender, receiver, Arc::default());
    let store = Store::open(path, key).unwrap();
    (WikiSyncer::new(way, store), events, commands)
}

/// A site with one space, and no copy yet.
pub(in crate::wiki) fn setup() -> Setup {
    let wiki = FakeWiki::start();
    let space = wiki.space("AB", "Team");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example-wiki.db");
    let key = DbKey::random().unwrap();
    let (syncer, events, commands) = syncer(&wiki, &path, &key);
    Setup {
        wiki,
        space,
        syncer,
        events,
        commands,
        path,
        key,
        _dir: dir,
    }
}

impl Setup {
    /// The process stops, and starts again.
    pub fn restart(&mut self) {
        let ahead = self.syncer.ahead;
        (self.syncer, self.events, self.commands) = syncer(&self.wiki, &self.path, &self.key);
        self.syncer.ahead = ahead;
        self.syncer.plans = Default::default();
    }

    /// Files go on a thread of their own from here on, for as long as someone has this.
    pub fn in_background(&mut self) -> Arc<Sender<WikiCommand>> {
        let commands = Arc::new(self.commands.clone());
        self.syncer.way.wake = Arc::downgrade(&commands);
        commands
    }

    /// The copy as another part of the app has it open.
    pub fn again(&self) -> Store {
        Store::open(&self.path, &self.key).unwrap()
    }

    /// Does everything that is due.
    pub fn settle(&mut self) {
        self.try_settle().unwrap();
    }

    fn try_settle(&mut self) -> Result<(), Halt> {
        while self.syncer.step()? == Some(Duration::ZERO) {}
        Ok(())
    }

    /// A minute later search counts again.
    pub fn forget_direct(&mut self) {
        self.syncer.direct.clear();
        self.syncer.direct_limits.clear();
    }

    /// Someone opens this page.
    pub fn look_open(&mut self, id: u64) {
        self.look(WikiCommand::Open(id));
    }

    /// Does this part, and what follows from it.
    pub fn only(&mut self, part: Part) {
        self.make_due(part);
        self.settle();
    }

    fn make_due(&mut self, part: Part) {
        self.events();
        self.wiki.forget_requests();
        self.syncer.plans = Default::default();
        self.syncer.extras_round = Instant::now();
        self.syncer.wake(part);
    }

    fn look(&mut self, command: WikiCommand) {
        self.make_due(Part::Names);
        self.commands.send(command).unwrap();
        self.settle();
    }

    pub fn store(&self) -> &Store {
        &self.syncer.store
    }

    pub fn events(&self) -> Vec<WikiEvent> {
        let all = std::iter::from_fn(|| self.events.try_recv().ok());
        all.map(|it| match it {
            SyncEvent::Wiki(event) => event,
            other => panic!("{other:?}"),
        })
        .collect()
    }

    /// The requests with this in them.
    pub fn asked(&self, part: &str) -> Vec<String> {
        let all = self.wiki.requests().into_iter();
        all.filter(|it| it.contains(part)).collect()
    }

    fn page(&self, id: u64) -> Content {
        self.store().content(id).unwrap().unwrap()
    }

    fn is_here(&self, id: u64) -> bool {
        self.store().content(id).unwrap().is_some()
    }

    fn labels(&self, id: u64) -> Option<Vec<String>> {
        self.page(id).extras.map(|it| it.labels)
    }

    fn found(&self, words: &str) -> Vec<u64> {
        let mut all: Vec<u64> = self
            .store()
            .words(words)
            .unwrap()
            .iter()
            .map(|it| it.id)
            .collect();
        all.sort();
        all
    }

    /// The text of the copy is that of the site.
    fn has_text(&self, id: u64) -> bool {
        let text = self.store().text(id).unwrap();
        text.is_some_and(|it| it.doc == self.wiki.text(id))
    }

    fn lock(&self, id: u64) -> Lock {
        let tree = self.store().tree(self.space).unwrap();
        tree.rows.iter().find(|it| it.id == id).unwrap().lock
    }

    fn reopen(&mut self) {
        let (path, key) = (self.path.clone(), self.key.clone());
        (self.syncer, self.events, self.commands) = syncer(&self.wiki, &path, &key);
    }
}

fn send(wiki: &FakeWiki, line: &str, body: Value) -> Value {
    let (status, answer) = wiki.send(line, body);
    assert!(status < 300, "{line}: {status} {answer}");
    answer
}

fn move_below(wiki: &FakeWiki, id: u64, target: u64) {
    let line = format!("PUT /wiki/rest/api/content/{id}/move/append/{target}");
    send(wiki, &line, json!({}));
}

fn trash(wiki: &FakeWiki, id: u64) {
    send(
        wiki,
        &format!("DELETE /wiki/api/v2/pages/{id}"),
        Value::Null,
    );
}

/// In every request for texts.
const TEXTS: &str = "body-format=atlas_doc_format";

/// Also in a copy from before Jirst kept that.
#[test]
fn apps_are_known() {
    let mut it = setup();
    it.settle();
    let app = crate::fake_wiki::APP;
    let old = [(app.to_string(), "Chat".to_string())];
    it.syncer.store.put_people(&old).unwrap();
    assert!(it.store().apps().unwrap().is_empty());
    it.reopen();
    it.settle();
    assert!(it.store().apps().unwrap().contains(app));
}

#[test]
fn first_copy() {
    let mut it = setup();
    let (wiki, space) = (it.wiki.clone(), it.space);
    let page = wiki.page(space, "Quotes", doc(&["granite"]));
    let below = wiki.page(page, "Below", doc(&["marble"]));
    let blog = wiki.blog(space, "News", doc(&["basalt"]));
    let folder = wiki.folder(page, "Drawer");
    let inside = wiki.page(folder, "Inside", doc(&["slate"]));
    wiki.label(page, "stone");
    wiki.comment(page, "nice");
    wiki.other_person().comment(blog, "well");
    wiki.categorize(space, "sales");
    it.settle();

    let tree = it.store().tree(space).unwrap();
    let rows: Vec<_> = tree.rows.iter().map(|it| (&*it.title, it.level)).collect();
    let wanted = [
        ("Team Home", 0),
        ("Quotes", 1),
        ("Below", 2),
        ("Drawer", 2),
        ("Inside", 3),
    ];
    assert_eq!(rows, wanted);
    assert_eq!((tree.other.len(), tree.archived.len()), (0, 0));
    for id in [page, below, blog, inside] {
        assert!(it.has_text(id));
    }
    assert_eq!(it.found("basalt"), [blog]);
    assert_eq!(it.found("stone"), [page]);
    let drawer = it.page(folder);
    assert_eq!((drawer.kind, drawer.parent), (Kind::Folder, Some(page)));
    assert!(drawer.made.is_some() && drawer.position.is_some());
    assert_eq!(drawer.owner.as_deref(), Some(ACCOUNT_ID));
    assert_eq!(it.store().comments(page).unwrap().len(), 1);
    assert_eq!(
        it.store().comments(blog).unwrap()[0].by.as_deref(),
        Some(OTHER_ID)
    );
    assert_eq!(
        it.store().person(OTHER_ID).unwrap().as_deref(),
        Some("Kim Kindly")
    );
    let team = it.store().space(space).unwrap().unwrap();
    assert_eq!((&*team.key, team.starred), ("AB", Some(false)));
    assert_eq!(team.categories, Some(vec!["sales".into()]));
    assert!(team.operations.unwrap().contains(&"create page".into()));
    assert!(it.store().is_copied().unwrap() && it.store().texts_complete().unwrap());
    assert!(it.store().extras_complete().unwrap());
    let events = it.events();
    assert!(
        events.contains(&WikiEvent::Progress { texts: 5, of: 5 }),
        "{events:?}"
    );
    assert!(events.contains(&WikiEvent::Tree(space)));
    assert!(
        !events.iter().any(|it| matches!(it, WikiEvent::Problem(_))),
        "{events:?}"
    );

    // Nothing changed, so nothing is fetched or told again.
    for part in [
        Part::Compare,
        Part::Comments,
        Part::Files,
        Part::Extras,
        Part::Changes,
    ] {
        it.only(part);
        assert_eq!(it.events(), [], "{part:?}");
    }
    it.only(Part::Compare);
    assert_eq!(it.asked(TEXTS), [""; 0]);
}

/// 700 pages take three requests. The third one gives 404, as everything does with a dead login.
#[test]
fn dead_login_in_the_middle() {
    let mut it = setup();
    let pages: Vec<u64> = (0..700)
        .map(|n| it.wiki.page(it.space, &format!("Page {n}"), doc(&["x"])))
        .collect();
    it.settle();
    it.make_due(Part::Compare);
    it.wiki
        .before(3, "GET /wiki/api/v2/pages?", |wiki| wiki.sign_out());
    let halt = it.try_settle().unwrap_err();
    assert!(matches!(halt, Halt::Asked(Asked::SignIn)));
    assert!(pages.iter().all(|id| it.is_here(*id)));
    assert_eq!(it.asked("v2/pages").len(), 3);
}

/// Halfway through asking for what is missing too.
#[test]
fn dead_login_everywhere() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let folder = it.wiki.folder(it.space, "Drawer");
    it.wiki.comment(page, "nice");
    let file = it.wiki.file(page, "a.png", b"x");
    it.settle();
    trash(&it.wiki, page);
    let parts = [
        "v2/spaces?",
        "v2/pages?sort",
        "v2/blogposts",
        "content/search",
        "v2/pages?id",
        "v2/footer-comments",
        "v2/inline-comments",
        "v2/attachments",
        "v2/tasks",
        "v2/pages/",
    ];
    for part in parts {
        let due = match part {
            "v2/footer-comments" | "v2/inline-comments" => Part::Comments,
            "v2/attachments" => Part::Files,
            "v2/tasks" => Part::Tasks,
            "v2/pages/" => Part::Open,
            _ => Part::Compare,
        };
        it.syncer.open = Some(page);
        it.make_due(due);
        it.wiki.before(1, part, |wiki| wiki.sign_out());
        let halt = it.try_settle().unwrap_err();
        assert!(matches!(halt, Halt::Asked(Asked::SignIn)), "{part}");
        assert!(it.is_here(page) && it.is_here(folder), "{part}");
        assert_eq!(it.store().comments(page).unwrap().len(), 1, "{part}");
        assert_eq!(it.store().files(page).unwrap()[0].id, file, "{part}");
        it.wiki.sign_in();
    }
}

/// Of what everyone can see, a dead login gets an empty list instead of a refusal. `n` is how often
/// it asks who we are before that says so.
#[test]
fn dead_login_with_empty_lists() {
    for (part, n, lists) in [
        (Part::Compare, 1, &["pages", "blogposts"][..]),
        (Part::Compare, 2, &["pages", "blogposts"]),
        (Part::Compare, 1, &["spaces"]),
        (Part::Comments, 1, &["footer-comments", "inline-comments"]),
        (Part::Files, 1, &["attachments"]),
        (Part::Tasks, 1, &["tasks"]),
        (Part::Open, 1, &["pages/{page}/footer-comments"]),
    ] {
        let mut it = setup();
        let task = json!({"type": "doc", "version": 1, "content": [
            {"type": "taskList", "attrs": {"localId": "l"}, "content": [
                {"type": "taskItem", "attrs": {"localId": "a", "state": "TODO"}, "content": [
                    {"type": "mention", "attrs": {"id": ACCOUNT_ID, "text": "@"}}]}]}]});
        let page = it.wiki.page(it.space, "Quotes", task);
        it.wiki.comment(page, "nice");
        it.wiki.file(page, "a.png", b"x");
        it.settle();
        it.syncer.open = Some(page);
        it.make_due(part);
        for list in lists {
            let list = list.replace("{page}", &page.to_string());
            let empty = json!({"results": [], "_links": {}});
            it.wiki
                .answer_with(&format!("GET /wiki/api/v2/{list}"), 200, empty);
        }
        it.wiki.before(n, "/myself", |wiki| wiki.sign_out());
        let halt = it.try_settle().unwrap_err();
        assert!(matches!(halt, Halt::Asked(Asked::SignIn)), "{lists:?}");
        assert!(it.is_here(page), "{lists:?} {n}");
        let store = it.store();
        let counts = [
            store.comments(page).unwrap().len(),
            store.files(page).unwrap().len(),
            store.tasks().unwrap().len(),
            store.spaces().unwrap().len(),
        ];
        assert_eq!(counts, [1; 4], "{lists:?}");
    }
}

#[test]
fn missed_change() {
    let mut it = setup();
    let pages: Vec<u64> = (0..130)
        .map(|n| it.wiki.page(it.space, &format!("Page {n}"), doc(&["old"])))
        .collect();
    it.settle();
    for id in &pages[..120] {
        it.wiki.publish(*id, doc(&["new"]));
    }
    // Someone opened the newest already, so the copy knows that one.
    it.look(WikiCommand::Open(pages[119]));
    it.only(Part::Changes);
    assert!(pages.iter().all(|id| it.has_text(*id)));
    assert_eq!(it.found("new").len(), 120);
    assert_eq!(
        it.asked("sort=-modified-date")
            .iter()
            .filter(|it| it.contains("v2/pages"))
            .count(),
        1
    );
}

#[test]
fn moved_page() {
    let mut it = setup();
    let old = it.wiki.page(it.space, "Old place", doc(&["x"]));
    let new = it.wiki.page(it.space, "New place", doc(&["x"]));
    let page = it.wiki.page(old, "Quotes", doc(&["x"]));
    let other = it.wiki.space("CD", "Other");
    let away = it.wiki.page(old, "Away", doc(&["x"]));
    it.settle();
    move_below(&it.wiki, page, new);
    let home = it.wiki.page(other, "There", doc(&["x"]));
    move_below(&it.wiki, away, home);
    it.only(Part::Compare);
    assert_eq!(it.page(page).parent, Some(new));
    assert_eq!(
        (it.page(away).parent, it.page(away).space),
        (Some(home), other)
    );
    let events = it.events();
    for space in [it.space, other] {
        assert!(events.contains(&WikiEvent::Tree(space)), "{events:?}");
    }
    let texts = it.asked(TEXTS).join(" ");
    assert!(
        ![page, away]
            .iter()
            .any(|id| texts.contains(&id.to_string())),
        "{texts}"
    );
}

#[test]
fn trashed_parent() {
    let mut it = setup();
    let up = it.wiki.page(it.space, "Up", doc(&["x"]));
    let parent = it.wiki.page(up, "Parent", doc(&["granite"]));
    let child = it.wiki.page(parent, "Child", doc(&["x"]));
    it.settle();
    trash(&it.wiki, parent);
    it.only(Part::Compare);
    assert_eq!(it.page(child).parent, Some(up));
    assert_eq!(it.page(parent).status, Life::Trashed);
    let tree = it.store().tree(it.space).unwrap();
    assert!(tree.rows.iter().all(|it| it.id != parent) && tree.other.is_empty());

    // Then it goes for good.
    let line = format!("DELETE /wiki/api/v2/pages/{parent}?purge=true");
    send(&it.wiki, &line, Value::Null);
    it.only(Part::Compare);
    assert!(!it.is_here(parent));
    assert_eq!(it.found("granite"), [0; 0]);
}

#[test]
fn archived_isnt_gone() {
    let mut it = setup();
    it.wiki.plan(License::Paid);
    let page = it.wiki.page(it.space, "Quotes", doc(&["granite"]));
    it.settle();
    let body = json!({"pages": [{"id": page}]});
    send(&it.wiki, "POST /wiki/rest/api/content/archive", body);
    it.only(Part::Compare);
    assert_eq!(it.page(page).status, Life::Archived);
    assert_eq!(it.found("granite"), [page]);
    let tree = it.store().tree(it.space).unwrap();
    assert_eq!(tree.archived.len(), 1);
}

#[test]
fn restricted_from_now_on() {
    let mut it = setup();
    it.wiki.plan(License::Paid);
    let kim = it.wiki.other_person();
    let page = kim.page(it.space, "Salaries", doc(&["granite"]));
    let below = kim.page(page, "Mine", doc(&["marble"]));
    kim.comment(page, "secret");
    kim.file(page, "list.png", b"x");
    it.settle();
    assert_eq!(it.store().find_files("LIST").unwrap().len(), 1);
    kim.restrict(page, "VIEW_RESTRICTED");
    it.only(Part::Compare);
    let mut gone = vec![page, below];
    gone.sort();
    let events = it.events().into_iter().filter_map(|it| match it {
        WikiEvent::Gone(mut ids) => {
            ids.sort();
            Some(ids)
        }
        _ => None,
    });
    assert_eq!(events.collect::<Vec<_>>(), [gone]);
    assert!(!it.is_here(page) && !it.is_here(below));
    for word in ["granite", "marble", "salaries"] {
        assert_eq!(it.found(word), [0; 0]);
    }
    assert_eq!(it.store().comments(page).unwrap().len(), 0);
    assert_eq!(it.store().find_files("list").unwrap().len(), 0);

    // They come back with their texts.
    kim.restrict(page, "OPEN");
    it.only(Part::Compare);
    assert!(it.has_text(page) && it.has_text(below));
    it.only(Part::Comments);
    it.only(Part::Files);
    assert_eq!(it.store().comments(page).unwrap().len(), 1);
    assert_eq!(it.store().files(page).unwrap().len(), 1);
}

/// A page that is changed while a list is read, one that is new, and one that Jirst can't read.
#[test]
fn list_changes_while_reading() {
    let mut it = setup();
    let pages: Vec<u64> = (0..260)
        .map(|n| it.wiki.page(it.space, &format!("Page {n}"), doc(&["old"])))
        .collect();
    it.settle();
    it.make_due(Part::Compare);
    let (last, space) = (*pages.iter().max().unwrap(), it.space);
    it.wiki.before(2, "GET /wiki/api/v2/pages?", move |wiki| {
        wiki.publish(last, doc(&["new"]));
        wiki.page(space, "Fresh", doc(&["x"]));
    });
    it.settle();
    assert!(pages.iter().all(|id| it.is_here(*id)));
    it.only(Part::Changes);
    assert!(it.has_text(last));
    assert_eq!(it.found("fresh").len(), 1);
}

#[test]
fn restart_in_the_first_copy() {
    let mut it = setup();
    let pages: Vec<u64> = (0..450)
        .map(|n| it.wiki.page(it.space, &format!("Page {n}"), doc(&["x"])))
        .collect();
    while it.store().count_texts().unwrap() < 200 {
        it.syncer.step().unwrap();
    }
    // The newest come first.
    assert!(it.has_text(pages[449]) && !it.has_text(pages[0]));
    it.reopen();
    it.settle();
    assert!(pages.iter().all(|id| it.has_text(*id)));
    let asked = it.asked(TEXTS).join(" ");
    for id in pages {
        let times = asked
            .split(' ')
            .filter(|it| **it == format!("id={id}"))
            .count();
        assert_eq!(times, 1);
    }
}

#[test]
fn restricted_to_a_group() {
    let mut it = setup();
    it.wiki.plan(License::Paid);
    let (seen, edited, open) = (
        it.wiki.page(it.space, "Seen by some", doc(&["x"])),
        it.wiki.page(it.space, "Edited by some", doc(&["x"])),
        it.wiki.page(it.space, "Open", doc(&["x"])),
    );
    let group = json!({"permissions": [{"operation": "read",
        "principals": [{"principalType": "group", "principalId": "sales"}]}]});
    send(
        &it.wiki,
        &format!("POST /wiki/api/v2/pages/{seen}/permissions"),
        group,
    );
    it.wiki.restrict(seen, "VIEW_RESTRICTED");
    it.wiki.restrict(edited, "EDIT_RESTRICTED");
    it.settle();
    assert_eq!(it.lock(seen), Lock::ForSeeing);
    assert_eq!(it.lock(edited), Lock::ForEditing);
    assert_eq!(it.lock(open), Lock::Open);
    let limits = it.page(seen).limits.unwrap();
    assert_eq!(limits.view.groups, ["sales"]);
    assert_eq!(limits.edit.people, [ACCOUNT_ID]);
}

#[test]
fn status_by_someone_else() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    it.settle();
    let line = format!("PUT /wiki/rest/api/content/{page}/state?status=current");
    let state = json!({"name": "Ready", "color": "#36b37e"});
    send(&it.wiki.other_person(), &line, state);
    it.only(Part::Extras);
    let status = it.page(page).extras.unwrap().status.unwrap();
    assert_eq!((&*status.name, &*status.colour), ("Ready", "#36b37e"));
}

#[test]
fn label_by_someone_else() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let kim = it.wiki.other_person();
    it.settle();
    kim.label(page, "stone");
    it.only(Part::Extras);
    assert_eq!(it.labels(page), Some(vec!["stone".into()]));
    assert_eq!(it.found("stone"), [page]);

    // At once on the open page, and search that is behind doesn't take it away again.
    it.wiki.search_lags(Duration::from_secs(20));
    kim.label(page, "marble");
    it.look(WikiCommand::Open(page));
    let both = Some(vec!["stone".into(), "marble".into()]);
    assert_eq!(it.labels(page), both);
    it.only(Part::Extras);
    assert_eq!(it.labels(page), both);
}

/// Search says nothing about something new for half a minute.
#[test]
fn extras_of_something_new() {
    let mut it = setup();
    it.settle();
    it.wiki.search_lags(Duration::from_secs(20));
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    it.wiki.label(page, "stone");
    it.only(Part::Changes);
    it.only(Part::Extras);
    assert_eq!(it.labels(page), None);
    it.wiki.wait(Duration::from_secs(30));
    it.only(Part::Extras);
    assert_eq!(it.labels(page), Some(vec!["stone".into()]));
    assert_eq!(it.syncer.extras_first.len(), 0);
}

#[test]
fn label_before_the_first_round() {
    let mut it = setup();
    for n in 0..210 {
        it.wiki.page(it.space, &format!("Page {n}"), doc(&["x"]));
    }
    it.settle();
    assert!(!it.store().extras_complete().unwrap());
    // It goes on there after a restart.
    it.reopen();
    it.settle();
    assert!(it.store().extras_complete().unwrap());
    assert_eq!(it.asked("cql=id in").len(), 2);
    assert!(it.events().contains(&WikiEvent::ExtrasComplete));
}

#[test]
fn resolved_by_someone() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["alpha beta"]));
    let kim = it.wiki.other_person();
    let (talk, stays) = (
        it.wiki.inline_comment(page, "alpha", "why?"),
        it.wiki.comment(page, "nice"),
    );
    let answer = json!({"parentCommentId": talk.to_string(),
        "body": {"representation": "atlas_doc_format", "value": doc(&["so"]).to_string()}});
    let reply = send(&kim, "POST /wiki/api/v2/inline-comments", answer);
    let reply: u64 = reply["id"].as_str().unwrap().parse().unwrap();
    it.settle();
    let comment = |it: &Setup, id: u64| {
        let all = it.store().comments(page).unwrap();
        all.into_iter().find(|it| it.id == id)
    };
    assert_eq!(comment(&it, reply).unwrap().parent, Some(talk));

    let line = format!("PUT /wiki/api/v2/inline-comments/{talk}");
    send(
        &kim,
        &line,
        json!({"version": {"number": 2}, "resolved": true}),
    );
    it.only(Part::Changes);
    assert!(!comment(&it, talk).unwrap().about.unwrap().resolved);
    it.only(Part::Comments);
    let now = comment(&it, talk).unwrap();
    assert_eq!(now.doc, doc(&["why?"]));
    let about = now.about.unwrap();
    assert_eq!(
        (about.resolved, about.by.as_deref()),
        (true, Some(OTHER_ID))
    );
    assert_eq!(it.events(), [WikiEvent::Changed(vec![page])]);
    assert_eq!(it.asked(TEXTS), [""; 0]);

    // Its answers stay, as talks of their own.
    send(
        &kim,
        &format!("DELETE /wiki/api/v2/inline-comments/{talk}"),
        Value::Null,
    );
    it.only(Part::Comments);
    assert!(comment(&it, talk).is_none() && comment(&it, stays).is_some());
    assert_eq!(comment(&it, reply).unwrap().parent, None);
}

/// The mark of a comment comes into the text without a new version.
#[test]
fn new_comment_on_words() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["alpha beta"]));
    it.settle();
    let kim = it.wiki.other_person();
    kim.inline_comment(page, "beta", "really?");
    kim.comment(page, "below");
    it.only(Part::Changes);
    assert_eq!(it.store().comments(page).unwrap().len(), 2);
    assert!(it.has_text(page));
    let requests = it.asked(TEXTS);
    assert!(
        requests.iter().any(|it| it.contains(&format!("id={page}"))),
        "{requests:?}"
    );
}

/// Comments that no round saw, few and many.
#[test]
fn missed_comments() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    it.settle();
    for (new, all) in [(3, 3), (30, 33)] {
        for n in 0..new {
            it.wiki.comment(page, &format!("comment {n}"));
        }
        it.only(Part::Comments);
        let found = it.store().comments(page).unwrap();
        assert_eq!(found.len(), all);
        assert!(found.iter().all(|it| it.doc["content"][0].is_object()));
    }
}

#[test]
fn file_deleted_elsewhere() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let gone = it.wiki.file(page, "Old plan.png", b"x");
    it.wiki.file(page, "Plan.png", b"x");
    it.settle();
    let names = |it: &Setup| -> Vec<String> {
        let all = it.store().find_files("plan").unwrap();
        all.into_iter().map(|it| it.name).collect()
    };
    assert_eq!(names(&it), ["Old plan.png", "Plan.png"]);
    send(
        &it.wiki,
        &format!("DELETE /wiki/api/v2/attachments/{gone}"),
        Value::Null,
    );
    it.only(Part::Files);
    assert_eq!(names(&it), ["Plan.png"]);
    assert_eq!(it.events(), [WikiEvent::Changed(vec![page])]);
}

/// Added after the first copy, on a page that nobody opened, and then there is no connection.
#[test]
fn file_never_opened() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    it.settle();
    it.wiki.other_person().file(page, "Façade east.png", b"x");
    it.only(Part::Changes);
    it.wiki.forget_requests();
    let found = it.store().find_files("east facade").unwrap();
    assert_eq!((found.len(), found[0].page), (1, page));
    assert_eq!(it.store().find_files("  ").unwrap().len(), 0);
    assert_eq!(it.wiki.requests(), [""; 0]);
}

#[test]
fn folder_made_just_now() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let old = it.wiki.folder(it.space, "Old");
    it.settle();
    it.wiki.search_lags(Duration::from_secs(20));
    let folder = it.wiki.folder(it.space, "New");
    it.look(WikiCommand::Open(folder));
    assert_eq!(it.page(folder).title, "New");
    // One that just moved: search still has the old place.
    move_below(&it.wiki, old, page);
    it.look(WikiCommand::Open(old));
    it.only(Part::Compare);
    assert!(it.is_here(folder));
    assert_eq!(it.page(old).parent, Some(page));

    // Search doesn't have it any more, and its own address says why.
    let line = format!("DELETE /wiki/api/v2/folders/{folder}");
    send(&it.wiki, &line, Value::Null);
    it.wiki.wait(Duration::from_secs(60));
    it.only(Part::Compare);
    assert_eq!(it.page(folder).status, Life::Trashed);
}

/// Atlassian asks both to wait, and the list goes on behind it.
#[test]
fn slow_down() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let jira = it.wiki.client();
    it.syncer.way.site = WikiAsk::new(jira.clone(), &account());
    it.wiki.trouble_at("v2/blogposts", Trouble::SlowDown(1));
    it.wiki.after(1, "v2/blogposts", move |_| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            // On the client that both have.
            assert!(matches!(jira.myself(), Err(ApiError::SlowDown { .. })));
        });
    });
    let start = Instant::now();
    it.settle();
    assert!(start.elapsed() > Duration::from_secs(2));
    assert!(it.has_text(page));
    assert_eq!(it.asked("v2/pages sort=id").len(), 1);
}

fn start(it: &Setup, path: &Path) -> (WikiSync, Events<SyncEvent>) {
    let (sender, events) = async_channel::unbounded();
    let sync = WikiSync::start(
        it.wiki.client(),
        &account(),
        path.into(),
        it.key.clone(),
        sender,
    );
    (sync, events)
}

fn wait_until(mut is_true: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_true() {
        // A busy Mac takes far longer over each try to open a file in use.
        assert!(start.elapsed() < Duration::from_secs(60), "it never came");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn without_confluence() {
    let it = setup();
    it.wiki
        .trouble_at("v2/spaces", Trouble::Refuse(403, "No Confluence"));
    let path = it.path.with_file_name("other-wiki.db");
    let (sync, events) = start(&it, &path);
    wait_until(|| it.wiki.requests().len() == 2);
    sync.look(WikiCommand::Focus(true));
    sync.look(WikiCommand::Open(5));
    std::thread::sleep(Duration::from_millis(200));
    let start = Instant::now();
    sync.stop();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(it.wiki.requests().len(), 2, "{:?}", it.wiki.requests());
    assert!(events.try_recv().is_err());
    assert!(!path.exists());
}

#[test]
fn on_its_own_thread() {
    let it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let path = it.path.with_file_name("other-wiki.db");
    let (sync, _events) = start(&it, &path);
    wait_until(|| path.exists());
    let read = || Store::read_only(&path, &it.key);
    wait_until(|| read().is_ok_and(|it| it.texts_complete().unwrap()));
    it.wiki.publish(page, doc(&["granite"]));
    sync.look(WikiCommand::Focus(true));
    wait_until(|| read().unwrap().words("granite").unwrap().len() == 1);
    assert!(matches!(
        sync.ask()
            .ask(|client| client.get("/wiki/api/v2/pages/1", &[])),
        Err(Asked::Gone)
    ));
    sync.stop();
}

#[test]
fn signs_out_once() {
    let it = setup();
    let path = it.path.with_file_name("other-wiki.db");
    it.wiki.sign_out();
    drop(Store::open(&path, &it.key).unwrap());
    let (sync, events) = start(&it, &path);
    let mut seen = Vec::new();
    wait_until(|| {
        seen.extend(std::iter::from_fn(|| events.try_recv().ok()));
        !seen.is_empty()
    });
    sync.look(WikiCommand::Focus(true));
    std::thread::sleep(Duration::from_millis(200));
    sync.stop();
    seen.extend(std::iter::from_fn(|| events.try_recv().ok()));
    assert_eq!(seen, [SyncEvent::Wiki(WikiEvent::SignIn)]);
}

fn write_draft(it: &mut Setup, page: u64) {
    let text = Text {
        title: "Mine".into(),
        doc: doc(&["mine"]),
        version: None,
    };
    let draft = Layer {
        content: page,
        kind: LayerKind::Draft,
        on: None,
        text,
        changed: Utc::now(),
    };
    it.syncer.store.put_layers(page, &[draft]).unwrap();
}

/// An administrator takes Confluence away, and gives it back.
#[test]
fn loses_confluence() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["granite"]));
    it.settle();
    write_draft(&mut it, page);
    for is_here in [true, false] {
        it.wiki
            .trouble_at("v2/spaces", Trouble::Refuse(403, "No Confluence"));
        it.only(Part::Compare);
        assert_eq!(it.is_here(page), is_here);
    }
    assert!(it.store().spaces().unwrap().is_empty());
    assert_eq!(it.store().drafts().unwrap().len(), 1);
    it.only(Part::Compare);
    assert!(it.has_text(page));
}

/// 80 of 100 pages are gone at once. That can be a mistake of the site.
#[test]
fn most_of_it_gone() {
    let mut it = setup();
    it.wiki.plan(License::Paid);
    let kim = it.wiki.other_person();
    let top = kim.page(it.space, "Top", doc(&["x"]));
    let below: Vec<u64> = (0..80)
        .map(|n| kim.page(top, &format!("Below {n}"), doc(&["x"])))
        .collect();
    it.settle();
    kim.restrict(top, "VIEW_RESTRICTED");
    it.only(Part::Compare);
    assert!(below.iter().all(|id| it.is_here(*id)));
    // The second time only what was missing both times goes.
    let late = kim.page(it.space, "Late", doc(&["x"]));
    it.only(Part::Changes);
    kim.restrict(late, "VIEW_RESTRICTED");
    it.only(Part::Compare);
    assert!(!below.iter().any(|id| it.is_here(*id)) && it.is_here(late));
    it.only(Part::Compare);
    assert!(!it.is_here(late));
}

#[test]
fn leaves_a_space() {
    let mut it = setup();
    let other = it.wiki.space("CD", "Marble team");
    let page = it.wiki.page(other, "Quotes", doc(&["granite"]));
    let stays = it.wiki.page(it.space, "Stays", doc(&["granite"]));
    it.settle();
    it.wiki.leave(other);
    it.only(Part::Compare);
    assert_eq!(it.store().space(other).unwrap(), None);
    assert!(!it.is_here(page));
    assert_eq!(it.found("granite"), [stays]);
    assert!(it.events().contains(&WikiEvent::Spaces));
}

#[test]
fn starred_space() {
    let mut it = setup();
    it.settle();
    let line = "PUT /wiki/rest/api/relation/favourite/from/user/current/to/space/AB";
    send(&it.wiki, line, json!({}));
    it.only(Part::Compare);
    let team: Space = it.store().space(it.space).unwrap().unwrap();
    assert_eq!(team.starred, Some(true));
    // What the list doesn't have stays.
    assert!(team.operations.is_some());
}

/// One text that Confluence can't give doesn't keep the others away.
#[test]
fn text_that_fails() {
    let mut it = setup();
    for n in 0..120 {
        it.wiki.page(it.space, &format!("Page {n}"), doc(&["x"]));
    }
    // 100, 25, 6 and 1 of them.
    for _ in 0..4 {
        it.wiki
            .trouble_at("v2/pages?id=", Trouble::Refuse(500, "Oops"));
    }
    it.settle();
    for _ in 0..8 {
        it.only(Part::Texts);
    }
    let pages: Vec<u64> = it.store().known(None).unwrap().into_keys().collect();
    let missing = pages.iter().filter(|id| !it.has_text(**id)).count();
    assert_eq!(missing, 1);

    // It can have been Confluence itself, so an hour later it's asked again.
    it.syncer.details_round = Instant::now();
    it.only(Part::Compare);
    assert!(pages.iter().all(|id| it.has_text(*id)));
}

#[test]
fn moves_out_of_a_space_that_goes() {
    let mut it = setup();
    let other = it.wiki.space("CD", "Other");
    let page = it.wiki.page(other, "Quotes", doc(&["x"]));
    let stays = it.wiki.page(other, "Stays", doc(&["x"]));
    let home = it.wiki.page(it.space, "Here", doc(&["x"]));
    it.settle();
    move_below(&it.wiki, page, home);
    it.wiki.leave(other);
    it.only(Part::Compare);
    assert_eq!(it.page(page).space, it.space);
    assert!(it.has_text(page) && !it.is_here(stays));
    assert!(it.store().space(other).unwrap().is_none());
}

#[test]
fn folder_that_fails() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let folder = it.wiki.folder(it.space, "Drawer");
    it.settle();
    move_below(&it.wiki, folder, page);
    it.make_due(Part::Compare);
    it.wiki
        .trouble_at("v2/folders/", Trouble::Refuse(500, "Oops"));
    it.settle();
    assert_eq!(it.asked("v2/folders/").len(), 1);
    assert_eq!(it.page(folder).parent, Some(page));
    let events = it.events();
    assert!(
        !events.iter().any(|it| matches!(it, WikiEvent::Problem(_))),
        "{events:?}"
    );
}

/// A part that fails says so once, and the others go on.
#[test]
fn part_that_fails() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    it.wiki.trouble_at("v2/tasks", Trouble::Refuse(500, "Oops"));
    it.settle();
    assert!(it.has_text(page) && it.store().extras_complete().unwrap());
    let problems = |it: &Setup| -> Vec<WikiEvent> {
        let all = it.events().into_iter();
        all.filter(|it| matches!(it, WikiEvent::Problem(_)))
            .collect()
    };
    let said = WikiEvent::Problem(Some("Can't reach Confluence".into()));
    assert_eq!(problems(&it), [said]);
    it.syncer.wake(Part::Tasks);
    it.settle();
    assert_eq!(problems(&it), [WikiEvent::Problem(None)]);
}

#[test]
fn opens_something_new() {
    let mut it = setup();
    it.settle();
    let page = it.wiki.page(it.space, "Quotes", doc(&["granite"]));
    it.wiki.label(page, "stone");
    let talk = it.wiki.comment(page, "nice");
    let blog = it.wiki.blog(it.space, "News", doc(&["marble"]));
    for id in [page, blog] {
        it.look(WikiCommand::Open(id));
        assert!(it.has_text(id));
        assert!(it.events().contains(&WikiEvent::Changed(vec![id])));
    }
    assert_eq!(it.page(blog).kind, Kind::Blog);
    assert_eq!(it.labels(page), Some(vec!["stone".into()]));
    let may = it.page(page).operations.unwrap();
    assert!(may.contains(&"update".into()) && may.contains(&"create comment".into()));
    assert_eq!(it.store().comments(page).unwrap()[0].id, talk);
    // Who can see it comes from search.
    assert!(it.page(page).limits.is_some());

    // Someone removes the comment while the page is open.
    send(
        &it.wiki,
        &format!("DELETE /wiki/api/v2/footer-comments/{talk}"),
        Value::Null,
    );
    it.look(WikiCommand::Open(page));
    assert_eq!(it.store().comments(page).unwrap().len(), 0);
}

/// Before any comment was read, the answers have to come along.
#[test]
fn opens_during_the_first_copy() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["alpha"]));
    let talk = it.wiki.inline_comment(page, "alpha", "why?");
    let answer = json!({"parentCommentId": talk.to_string(),
        "body": {"representation": "atlas_doc_format", "value": doc(&["so"]).to_string()}});
    send(&it.wiki, "POST /wiki/api/v2/inline-comments", answer);
    it.commands.send(WikiCommand::Open(page)).unwrap();
    it.syncer.step().unwrap();
    assert!(it.has_text(page) && !it.store().is_copied().unwrap());
    let found = it.store().comments(page).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[1].parent, Some(talk));
    it.settle();
    assert!(it.store().is_copied().unwrap());
}

/// The space that someone looks at doesn't wait for all the others.
#[test]
fn watches_during_the_first_copy() {
    let mut it = setup();
    for n in 0..260 {
        it.wiki.page(it.space, &format!("Page {n}"), doc(&["x"]));
    }
    let other = it.wiki.space("CD", "Other");
    let page = it.wiki.page(other, "Quotes", doc(&["x"]));
    let folder = it.wiki.folder(page, "Drawer");
    let commands = it.commands.clone();
    let path = it.path.clone();
    let key = it.key.clone();
    it.wiki.after(1, "GET /wiki/api/v2/pages?", move |_| {
        commands.send(WikiCommand::Watch(other)).unwrap();
    });
    let (seen, is_whole) = mpsc::channel();
    it.wiki.before(
        1,
        "cql=type+in+%28folder%2C+whiteboard%2C+database%2C+embed%2C+slide%29&",
        move |_| {
            let tree = Store::read_only(&path, &key).unwrap().tree(other).unwrap();
            let _ = seen.send(tree.rows.iter().any(|it| it.id == folder));
        },
    );
    it.settle();
    // Before the list of all folders was asked, those of this space were there.
    assert!(is_whole.recv().unwrap());
}

#[test]
fn opens_something_gone() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["granite"]));
    it.settle();
    trash(&it.wiki, page);
    let line = format!("DELETE /wiki/api/v2/pages/{page}?purge=true");
    send(&it.wiki, &line, Value::Null);
    for id in [page, 5] {
        it.look(WikiCommand::Open(id));
        assert!(it.events().contains(&WikiEvent::Gone(vec![id])));
        assert!(!it.is_here(id));
    }
    it.wiki
        .trouble_at("v2/pages/7", Trouble::Refuse(500, "Oops"));
    it.look(WikiCommand::Open(7));
    assert!(
        it.events()
            .contains(&WikiEvent::CantOpen(7, Asked::Offline))
    );
}

/// A new page of this computer is nothing that Confluence knows.
#[test]
fn page_that_is_only_here() {
    let mut it = setup();
    it.settle();
    let mine = Content {
        id: crate::edits::new_id(),
        version: None,
        title: "Mine".into(),
        ..it.page(it.store().tree(it.space).unwrap().rows[0].id)
    };
    it.syncer
        .store
        .put_content(std::slice::from_ref(&mine))
        .unwrap();
    it.look(WikiCommand::Open(mine.id));
    it.only(Part::Compare);
    it.only(Part::Extras);
    assert!(it.is_here(mine.id));
    assert_eq!(it.asked(&mine.id.to_string()), [""; 0]);
}

/// The answer to an own change is stored, and a list from before it comes in.
#[test]
fn older_list_loses() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    it.settle();
    let mut newer = it.page(page);
    let version = newer.version.as_mut().unwrap();
    (version.number, version.at) = (2, version.at + chrono::Duration::hours(1));
    newer.title = "Prices".into();
    it.syncer.store.put_content(&[newer]).unwrap();
    it.only(Part::Compare);
    it.only(Part::Changes);
    assert_eq!(it.page(page).title, "Prices");
}

#[test]
fn watches_a_space() {
    let mut it = setup();
    let other = it.wiki.space("CD", "Other");
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let up = it.wiki.page(it.space, "Up", doc(&["x"]));
    let folder = it.wiki.folder(it.space, "Drawer");
    let stays = it.wiki.page(other, "Stays", doc(&["x"]));
    let away = it.wiki.page(it.space, "Away", doc(&["x"]));
    it.settle();
    move_below(&it.wiki, page, up);
    move_below(&it.wiki, away, stays);
    it.look(WikiCommand::Watch(it.space));
    assert_eq!(it.page(page).parent, Some(up));
    assert_eq!(it.page(away).space, other);
    assert!(it.is_here(stays) && it.is_here(folder));
    let lists = it.asked("sort=id");
    assert!(!lists.is_empty() && lists.iter().all(|one| one.contains("space-id=")));
}

#[test]
fn tasks_of_mine() {
    let mut it = setup();
    let item = |local: &str, who: &str, words: &str| {
        json!({"type": "taskItem", "attrs": {"localId": local, "state": "TODO"}, "content": [
            {"type": "mention", "attrs": {"id": who, "text": "@"}},
            {"type": "text", "text": words}]})
    };
    let list = |items: Vec<Value>| {
        json!({"type": "doc", "version": 1, "content": [
            {"type": "taskList", "attrs": {"localId": "l"}, "content": items}]})
    };
    let kim = it.wiki.other_person();
    let given = kim.page(it.space, "Plan", list(vec![item("a", ACCOUNT_ID, "call")]));
    let own = it
        .wiki
        .page(it.space, "Mine", list(vec![item("b", OTHER_ID, "write")]));
    kim.page(it.space, "Theirs", list(vec![item("c", OTHER_ID, "sing")]));
    it.settle();
    let pages = |it: &Setup| -> Vec<u64> {
        let all = it.store().tasks().unwrap();
        let mut all: Vec<u64> = all.iter().map(|it| it.page).collect();
        all.sort();
        all
    };
    let mut both = [given, own];
    both.sort();
    assert_eq!(pages(&it), both);
    it.look(WikiCommand::Tasks);
    assert_eq!(it.events(), []);
    // Taken out of the page.
    kim.publish(given, doc(&["x"]));
    it.look(WikiCommand::Tasks);
    assert_eq!(pages(&it), [own]);
    assert_eq!(it.events(), [WikiEvent::Tasks]);

    let of = |of: crate::wiki::Of| {
        let site = &it.syncer.way.site;
        let all = site.ask(|client| crate::wiki::calls::tasks::tasks(client, &of));
        all.unwrap().len()
    };
    use crate::wiki::Of;
    assert_eq!(of(Of::Space(it.space)), 2);
    assert_eq!(of(Of::Page(own)), 1);
    assert_eq!(of(Of::Person(OTHER_ID.into())), 2);
}

#[test]
fn copy_again() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["granite"]));
    it.settle();
    write_draft(&mut it, page);
    it.look(WikiCommand::CopyAgain { loses_drafts: true });
    assert!(it.has_text(page) && it.store().is_copied().unwrap());
    assert_eq!(
        it.asked(TEXTS)
            .iter()
            .filter(|it| it.contains("/v2/pages "))
            .count(),
        1
    );
    assert_eq!(it.store().drafts().unwrap().len(), 1);
}

/// With another key the file doesn't open, so it has to go.
#[test]
fn file_that_doesnt_open() {
    let it = setup();
    let path = it.path.with_file_name("other-wiki.db");
    drop(Store::open(&path, &DbKey::random().unwrap()).unwrap());
    let (sync, events) = start(&it, &path);
    let mut seen = None;
    wait_until(|| {
        seen = events.try_recv().ok();
        seen.is_some()
    });
    let lost = WikiEvent::Unreadable { loses_drafts: true };
    assert_eq!(seen, Some(SyncEvent::Wiki(lost)));
    sync.look(WikiCommand::CopyAgain { loses_drafts: true });
    let read = || Store::read_only(&path, &it.key);
    wait_until(|| read().is_ok_and(|it| it.is_copied().unwrap()));
    sync.stop();
}

/// Something else is in the way, and "Try again" doesn't wait for the next time.
#[test]
fn now_opens_again() {
    let it = setup();
    let path = it.path.with_file_name("busy-wiki.db");
    std::fs::create_dir(&path).unwrap();
    let (sync, events) = start(&it, &path);
    let next = |is_problem: bool| {
        wait_until(|| {
            let event = events.try_recv().ok();
            matches!(event, Some(SyncEvent::Wiki(WikiEvent::Problem(why))) if why.is_some() == is_problem)
        });
    };
    next(true);
    std::fs::remove_dir(&path).unwrap();
    let start = Instant::now();
    sync.look(WikiCommand::Now);
    next(false);
    assert!(start.elapsed() < retry(1) / 2);
    sync.stop();
}

/// A row that can't be read says so, instead of looking empty.
#[test]
fn damaged_row() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    it.settle();
    let sql = "UPDATE content SET kind = 'nonsense' WHERE id = ?1";
    it.syncer.store.db.execute(sql, [page as i64]).unwrap();
    it.only(Part::Compare);
    let said = WikiEvent::Unreadable {
        loses_drafts: false,
    };
    assert!(it.events().contains(&said));
}

/// The numbers of the design, for a release build:
/// `cargo test --release -p jirst-core --lib -- --ignored --nocapture wiki::sync::tests::twenty`
#[test]
#[ignore = "takes a minute, and only means something in a release build"]
fn twenty_thousand_pages() {
    let mut it = setup();
    let words = "Some words about quotes and roofs that are here to fill a page. ".repeat(20);
    let text = doc(&[&*words; 18]);
    let mut under = it.space;
    for n in 0..20_000 {
        let page = it.wiki.page(under, &format!("Page {n}"), text.clone());
        if n % 40 == 0 {
            under = if n % 400 == 0 { it.space } else { page };
        }
    }
    it.wiki.delay(Duration::from_millis(100));
    let start = Instant::now();
    while !it.store().is_copied().unwrap() {
        it.syncer.step().unwrap();
    }
    println!("tree after {:.1} s", start.elapsed().as_secs_f32());
    let (lists, texts) = (Instant::now(), it.store().count_texts().unwrap());
    while lists.elapsed() < Duration::from_secs(30) && !it.store().texts_complete().unwrap() {
        it.syncer.step().unwrap();
    }
    let texts = it.store().count_texts().unwrap() - texts;
    println!("{texts} texts in {:.1} s", lists.elapsed().as_secs_f32());
    it.make_due(Part::Compare);
    let start = Instant::now();
    it.syncer.step().unwrap();
    println!("comparison in {:.1} s", start.elapsed().as_secs_f32());
    let start = Instant::now();
    it.syncer.store.texts_missing().unwrap();
    println!("what is missing in {} ms", start.elapsed().as_millis());
}

/// The file still opens, and part of it can't be read. When that is only the content of a table,
/// emptying it works. Otherwise the file has to go.
#[test]
fn damaged_file() {
    use std::io::{Seek, SeekFrom, Write};
    const PAGE: u64 = 4096;
    for (what, wanted) in [("rows", &[false][..]), ("pages", &[false, true])] {
        let mut it = setup();
        let pages: Vec<u64> = (0..50)
            .map(|n| it.wiki.page(it.space, &format!("Page {n}"), doc(&["x"])))
            .collect();
        it.settle();
        let path = it.path.with_file_name("other-wiki.db");
        let db = &it.store().db;
        db.execute("VACUUM INTO ?1", [path.to_str().unwrap()])
            .unwrap();
        let copy = Store::open(&path, &it.key).unwrap();
        if what == "rows" {
            // Jirst can't read these, but it can empty the table.
            let sql = "UPDATE content SET kind = 'nonsense'";
            copy.db.execute(sql, []).unwrap();
        } else {
            let sql = "SELECT rootpage FROM sqlite_schema WHERE name = 'content'";
            let root: i64 = copy.db.query_row(sql, [], |row| row.get(0)).unwrap();
            let mut file = std::fs::File::options().write(true).open(&path).unwrap();
            file.seek(SeekFrom::Start((root as u64 - 1) * PAGE))
                .unwrap();
            file.write_all(&[7; PAGE as usize]).unwrap();
        }
        drop(copy);

        let (sync, events) = start(&it, &path);
        let mut lost = Vec::new();
        wait_until(|| {
            while let Ok(SyncEvent::Wiki(event)) = events.try_recv() {
                if let WikiEvent::Unreadable { loses_drafts } = event {
                    // Each part can say it, and a late yes to one question is none to the other.
                    lost.push(loses_drafts);
                    sync.look(WikiCommand::CopyAgain { loses_drafts });
                }
            }
            let is_whole = |store: Store| {
                let has = |id: &u64| {
                    let text = store.text(*id).is_ok_and(|it| it.is_some());
                    text && store.content(*id).is_ok_and(|it| it.is_some())
                };
                pages.iter().all(has)
            };
            !lost.is_empty() && Store::read_only(&path, &it.key).is_ok_and(is_whole)
        });
        sync.stop();
        lost.dedup();
        assert_eq!(lost, wanted, "{what}");
    }
}

#[test]
fn made_by_a_newer_jirst() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    it.settle();
    write_draft(&mut it, page);
    let sql = "INSERT INTO layout VALUES ('from the future')";
    it.store().db.execute(sql, []).unwrap();
    let (sync, events) = start(&it, &it.path);
    let mut seen = None;
    wait_until(|| {
        seen = events.try_recv().ok();
        seen.is_some()
    });
    assert_eq!(seen, Some(SyncEvent::Wiki(WikiEvent::NeedsUpdate)));
    sync.look(WikiCommand::CopyAgain { loses_drafts: true });
    std::thread::sleep(Duration::from_millis(200));
    sync.stop();
    assert_eq!(it.store().drafts().unwrap().len(), 1);
}

/// Another Jirst writes for so long that this one gives up waiting.
#[test]
fn file_in_use() {
    let mut it = setup();
    it.settle();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let sql = "DROP TABLE text_again; DELETE FROM layout WHERE name = 'texts to ask again';
               BEGIN IMMEDIATE";
    it.store().db.execute_batch(sql).unwrap();
    let (sync, events) = start(&it, &it.path);
    let mut seen = Vec::new();
    let mut said = |count: usize| {
        wait_until(|| {
            seen.extend(events.try_recv().ok());
            seen.len() >= count
        });
        seen.clone()
    };
    let first = said(1);
    assert!(
        matches!(first[..], [SyncEvent::Wiki(WikiEvent::Problem(Some(_)))]),
        "{first:?}"
    );
    // Someone opens a page meanwhile.
    sync.look(WikiCommand::Open(page));
    it.store().db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(said(2)[1], SyncEvent::Wiki(WikiEvent::Problem(None)));
    let opened = SyncEvent::Wiki(WikiEvent::Changed(vec![page]));
    wait_until(|| events.try_recv().is_ok_and(|it| it == opened));
    sync.stop();
}

/// The comment is stored before the text with its mark comes.
#[test]
fn stops_before_the_text_of_a_comment() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["alpha beta"]));
    it.settle();
    it.wiki
        .other_person()
        .inline_comment(page, "beta", "really?");
    it.make_due(Part::Changes);
    while it.store().comments(page).unwrap().is_empty() {
        it.syncer.step().unwrap();
    }
    assert!(!it.has_text(page));
    it.reopen();
    it.wiki
        .trouble_at("v2/pages?id=", Trouble::Refuse(500, "Oops"));
    it.settle();
    assert!(!it.has_text(page));
    it.syncer.details_round = Instant::now();
    it.only(Part::Compare);
    assert!(it.has_text(page));
    it.only(Part::Texts);
    assert_eq!(it.asked(TEXTS), [""; 0]);
}

#[test]
fn extras_that_fail() {
    let mut it = setup();
    let pages: Vec<u64> = (0..5)
        .map(|n| it.wiki.page(it.space, &format!("Page {n}"), doc(&["x"])))
        .collect();
    let bad = pages[2];
    let fail = |it: &Setup| {
        // Wherever it is in the question.
        for part in [format!("%28{bad}"), format!("%2C+{bad}")] {
            for _ in 0..20 {
                it.wiki.trouble_at(&part, Trouble::Refuse(500, "Oops"));
            }
        }
    };
    for id in &pages {
        it.wiki.label(*id, "stone");
    }
    fail(&it);
    it.settle();
    for _ in 0..10 {
        it.only(Part::Extras);
    }
    assert!(it.store().extras_complete().unwrap());
    let has = |it: &Setup, label: &str| -> Vec<bool> {
        let has = |id: &u64| it.labels(*id).is_some_and(|it| it.contains(&label.into()));
        pages.iter().map(has).collect()
    };
    let all_but_one = [true, true, false, true, true];
    assert_eq!(has(&it, "stone"), all_but_one);

    // The same for what just changed, also while someone looks at the one that fails.
    for id in &pages {
        it.wiki.publish(*id, doc(&["y"]));
        it.wiki.label(*id, "granite");
    }
    it.syncer.open = Some(bad);
    it.only(Part::Changes);
    let round = Instant::now() + HOUR;
    for _ in 0..10 {
        it.make_due(Part::Extras);
        it.syncer.extras_round = round;
        it.settle();
    }
    assert_eq!(has(&it, "granite"), all_but_one);
    assert_eq!(it.syncer.extras_first.len(), 0);
}

#[test]
fn answer_in_two_parts() {
    let mut it = setup();
    let pages = ["One", "Two"].map(|it_is| it.wiki.page(it.space, it_is, doc(&["x"])));
    it.settle();
    pages.iter().for_each(|id| trash(&it.wiki, *id));
    it.make_due(Part::Compare);
    it.wiki.before(1, "v2/pages?id=", move |wiki| {
        let some = |id: u64, next: Value| {
            json!({"results": [{"id": id.to_string()}], "_links": {"next": next}})
        };
        let more = json!("/wiki/api/v2/blogposts?limit=1");
        wiki.answer_with("GET /wiki/api/v2/pages", 200, some(pages[0], more));
        let last = some(pages[1], Value::Null);
        wiki.answer_with("GET /wiki/api/v2/blogposts", 200, last);
    });
    it.settle();
    assert!(pages.iter().all(|id| it.is_here(*id)));
}

/// Search never finds anything in an archived space.
#[test]
fn slides_in_an_archived_space() {
    for archived in [false, true] {
        let mut it = setup();
        it.settle();
        // The fake has no slides, so search misses these.
        let slides = Content {
            id: 5,
            kind: Kind::Slides,
            ..it.page(it.store().tree(it.space).unwrap().rows[0].id)
        };
        it.syncer.store.put_content(&[slides]).unwrap();
        if archived {
            it.wiki.archive(it.space);
        }
        it.only(Part::Compare);
        assert!(it.is_here(5));
        it.only(Part::Compare);
        assert_eq!(it.is_here(5), archived);
    }
}

#[test]
fn comment_that_fails() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let old = it.wiki.comment(page, "old");
    it.settle();
    let new = it.wiki.comment(page, "new");
    let line = format!("DELETE /wiki/api/v2/footer-comments/{old}");
    send(&it.wiki, &line, Value::Null);
    let part = format!("v2/footer-comments/{new}");
    it.wiki.trouble_at(&part, Trouble::Refuse(500, "Oops"));
    it.only(Part::Comments);
    assert_eq!(it.store().comments(page).unwrap(), []);
    it.only(Part::Comments);
    assert_eq!(it.store().comments(page).unwrap()[0].id, new);
}

#[test]
fn opens_something_shared_just_now() {
    let mut it = setup();
    it.wiki.plan(License::Paid);
    let kim = it.wiki.other_person();
    let page = kim.page(it.space, "Salaries", doc(&["x"]));
    let first = kim.comment(page, "first");
    let text = json!({"representation": "atlas_doc_format", "value": doc(&["answer"]).to_string()});
    let body = json!({"parentCommentId": first.to_string(), "body": text});
    send(&kim, "POST /wiki/api/v2/footer-comments", body);
    kim.restrict(page, "VIEW_RESTRICTED");
    it.settle();
    assert!(!it.is_here(page));
    kim.restrict(page, "OPEN");
    // The answers don't come the first time.
    it.wiki
        .trouble_at("/children", Trouble::Refuse(500, "Oops"));
    it.look(WikiCommand::Open(page));
    it.only(Part::Open);
    assert_eq!(it.store().comments(page).unwrap().len(), 2);
}

#[test]
fn problem_goes_with_a_new_copy() {
    let mut it = setup();
    it.wiki.trouble_at("v2/tasks", Trouble::Refuse(500, "Oops"));
    it.settle();
    let loses_drafts = false;
    it.commands
        .send(WikiCommand::CopyAgain { loses_drafts })
        .unwrap();
    it.settle();
    let mut problems = it.events().into_iter();
    let last = problems.rfind(|it| matches!(it, WikiEvent::Problem(_)));
    assert_eq!(last, Some(WikiEvent::Problem(None)));
}

/// "Try again" is about what didn't work, which would wait for minutes.
#[test]
fn now_tries_again() {
    let mut it = setup();
    it.wiki.trouble_at("v2/tasks", Trouble::Refuse(500, "Oops"));
    it.settle();
    let mut said = it.events().into_iter();
    let last = said.rfind(|it| matches!(it, WikiEvent::Problem(_)));
    assert!(matches!(last, Some(WikiEvent::Problem(Some(_)))));
    it.commands.send(WikiCommand::Now).unwrap();
    it.settle();
    let mut said = it.events().into_iter();
    let last = said.rfind(|it| matches!(it, WikiEvent::Problem(_)));
    assert_eq!(last, Some(WikiEvent::Problem(None)));
}

#[test]
fn changes_that_break_off() {
    let mut it = setup();
    let pages: Vec<u64> = (0..130)
        .map(|n| it.wiki.page(it.space, &format!("Page {n}"), doc(&["old"])))
        .collect();
    it.settle();
    for id in &pages {
        it.wiki.publish(*id, doc(&["new"]));
    }
    it.make_due(Part::Changes);
    it.wiki.after(1, "sort=-modified-date", |wiki| {
        wiki.trouble_at("v2/pages?", Trouble::Refuse(500, "Oops"));
    });
    it.settle();
    // The newest are known now, so only a comparison finds the rest.
    it.only(Part::Changes);
    it.only(Part::Compare);
    assert!(pages.iter().all(|id| it.has_text(*id)));
}

#[test]
fn many_folders_move() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["x"]));
    let folders: Vec<u64> = (0..60)
        .map(|n| it.wiki.folder(it.space, &format!("Drawer {n}")))
        .collect();
    it.settle();
    folders
        .iter()
        .for_each(|id| move_below(&it.wiki, *id, page));
    it.only(Part::Compare);
    assert!(folders.iter().all(|id| it.page(*id).parent == Some(page)));
    assert!(it.asked("v2/folders/").len() <= 50);
}

#[test]
fn problem_goes_with_a_new_file() {
    let it = setup();
    let way = it.syncer.way;
    way.tell_problem(Some("Oops".into()));
    way.tell_problem(Some("Oops".into()));
    way.open(&it.path, &it.key).unwrap();
    let all = std::iter::from_fn(|| it.events.try_recv().ok());
    let wanted = [Some("Oops".into()), None].map(|it| SyncEvent::Wiki(WikiEvent::Problem(it)));
    assert_eq!(all.collect::<Vec<_>>(), wanted);
}

/// Someone reads the page before the comments of the site were read once.
#[test]
fn comment_on_words_in_the_first_copy() {
    let mut it = setup();
    let page = it.wiki.page(it.space, "Quotes", doc(&["alpha beta"]));
    it.commands.send(WikiCommand::Open(page)).unwrap();
    while !it.has_text(page) {
        it.syncer.step().unwrap();
    }
    let kim = it.wiki.other_person();
    kim.inline_comment(page, "beta", "really?");
    it.settle();
    assert_eq!(it.store().comments(page).unwrap().len(), 1);
    assert!(it.has_text(page));
}

/// Its text failed before, at the same version.
#[test]
fn comment_on_a_text_that_failed() {
    let mut it = setup();
    it.settle();
    let page = it.wiki.page(it.space, "Quotes", doc(&["alpha beta"]));
    it.wiki
        .trouble_at("v2/pages?id=", Trouble::Refuse(500, "Oops"));
    it.only(Part::Changes);
    assert!(!it.has_text(page));
    it.look(WikiCommand::Open(page));
    assert!(it.has_text(page));
    let kim = it.wiki.other_person();
    kim.inline_comment(page, "beta", "really?");
    it.only(Part::Changes);
    assert!(it.has_text(page));
}

#[test]
fn search_that_is_down() {
    let mut it = setup();
    it.wiki.page(it.space, "Quotes", doc(&["x"]));
    for _ in 0..12 {
        it.wiki
            .trouble_at("cql=id+in", Trouble::Refuse(500, "Oops"));
    }
    it.settle();
    // Both pages are stepped over, and then the round is at its end.
    for _ in 0..3 {
        it.only(Part::Extras);
    }
    assert!(!it.store().extras_complete().unwrap());
    for _ in 0..20 {
        it.only(Part::Extras);
    }
    assert!(it.store().extras_complete().unwrap());
}
