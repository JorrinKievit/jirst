//! Labels, stars, likes, watches, status, owner, what is around the title, and action items.

use super::*;
use crate::{
    fake_wiki::OTHER_ID,
    wiki::{Cover, Extras, PageStatus, Watched, calls::classification},
};

type Changed = Result<Result<Undo, NotNow>, StoreError>;

impl Page {
    fn extras(&mut self) -> Extras {
        let id = self.id;
        self.store().content(id).unwrap().unwrap().extras.unwrap()
    }

    /// Does this as the app does it.
    pub(super) fn change(
        &mut self,
        act: impl FnOnce(&mut Store, u64, DateTime<Utc>) -> Changed,
    ) -> Undo {
        let (id, now) = (self.id, self.now());
        act(self.store(), id, now).unwrap().unwrap()
    }

    pub(super) fn undo(&mut self, undo: &Undo) -> Undo {
        self.change(|store, _, now| store.undo(undo, now))
    }

    fn label(&mut self, add: &[&str], remove: &[&str]) -> Undo {
        self.change(|store, id, now| store.set_labels(id, add, remove, now))
    }

    fn labels_there(&self) -> Vec<String> {
        let line = format!("GET /wiki/api/v2/pages/{}/labels", self.id);
        let (_, all) = self.it.wiki.send(&line, Value::Null);
        let all = all["results"].as_array().unwrap().iter();
        let own = all.filter(|it| it["prefix"] == "global");
        let mut own: Vec<String> = own.map(|it| it["name"].as_str().unwrap().into()).collect();
        own.sort();
        own
    }

    fn property(&self, key: &str) -> Option<Value> {
        let line = format!("GET /wiki/api/v2/pages/{}/properties?key={key}", self.id);
        let all = self.it.wiki.send(&line, Value::Null).1;
        all["results"].get(0).map(|it| it["value"].clone())
    }

    fn changes_sent(&self, part: &str) -> usize {
        let all = self.it.asked(part).into_iter();
        all.filter(|it| !it.starts_with("GET")).count()
    }

    /// The answer gets lost, first after Confluence did it and then before. Both times it is done
    /// in the end, and the first time nothing goes out twice.
    fn lose_answers(&mut self, sent: &str, act: impl Fn(&mut Page), undo: impl Fn(&mut Page)) {
        act(self);
        self.it.wiki.trouble(Trouble::LoseAfter);
        self.it.wiki.forget_requests();
        self.send();
        self.it.restart();
        self.finish();
        assert_eq!(self.states(), [], "{sent}");
        assert_eq!(self.changes_sent(sent), 1, "{sent}");
        undo(self);
        self.finish();
        assert_eq!(self.states(), [], "{sent}");

        act(self);
        self.it.wiki.trouble(Trouble::LoseBefore);
        self.it.wiki.forget_requests();
        self.send();
        self.wait(1);
        self.send();
        assert_eq!(self.changes_sent(sent), 1, "{sent}: it can still arrive");
        self.finish();
        assert_eq!(self.states(), [], "{sent}");
        assert_eq!(self.changes_sent(sent), 2, "{sent}");
    }
}

fn status(name: &str) -> PageStatus {
    PageStatus {
        name: name.into(),
        colour: "#ff7452".into(),
    }
}

#[test]
fn label_on_both_sides() {
    let mut p = page(&["a"]);
    p.kim.label(p.id, "old");
    p.it.only(Part::Changes);
    p.it.look_open(p.id);
    let undo = p.label(&["Two Words", "old"], &[]);
    assert_eq!(p.extras().labels, ["old", "two-words"], "at once");
    p.kim.label(p.id, "kim");
    p.send();
    assert_eq!(p.labels_there(), ["kim", "old", "two-words"]);
    assert_eq!(p.states(), []);
    let _ = p.undo(&undo);
    assert_eq!(p.extras().labels, ["old", "kim"]);
    p.send();
    assert_eq!(p.labels_there(), ["kim", "old"]);

    // Kim took it off already.
    let _ = p.label(&[], &["kim"]);
    let line = format!("DELETE /wiki/rest/api/content/{}/label?name=kim", p.id);
    p.kim.send(&line, Value::Null);
    p.send();
    assert_eq!((p.states(), p.labels_there()), (vec![], vec!["old".into()]));
}

#[test]
fn labels_that_cannot_be() {
    let mut p = page(&["a"]);
    let (id, now) = (p.id, p.now());
    let made = p.store().set_labels(id, &["fine", "a:b"], &[], now);
    assert_eq!(made.unwrap(), Err(NotNow::InLabel(':')));
    assert_eq!(p.states(), [], "all of them or none");
    assert_eq!(label("  A  b\tc/d+é ").unwrap(), "a-b-c/d+é");
    // A name that needs care in an address.
    let _ = p.label(&["a/b+é"], &[]);
    p.send();
    assert_eq!(p.labels_there(), ["a/b+é"]);
    let _ = p.label(&[], &["a/b+é"]);
    p.send();
    assert_eq!((p.states(), p.labels_there()), (vec![], vec![]));
}

#[test]
fn like_twice_quickly() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    p.it.wiki.forget_requests();
    let like = |p: &mut Page, on| p.change(|store, id, now| store.like(id, on, now));
    let _ = like(&mut p, true);
    assert_eq!((p.extras().likes, p.extras().liked), (1, Some(true)));
    let _ = like(&mut p, false);
    assert_eq!(p.states(), [], "back where it was");
    let undo = like(&mut p, true);
    p.send();
    let sent = |p: &Page| p.it.asked("/relation/like/").len();
    assert_eq!((sent(&p), p.extras().likes), (1, 1));
    assert!(like(&mut p, true).is_empty(), "it has that already");

    // Search is behind, and doesn't bring the old number back.
    p.it.wiki.search_lags(Duration::from_secs(20));
    let _ = p.undo(&undo);
    p.send();
    p.it.only(Part::Extras);
    assert_eq!(
        (sent(&p), p.extras().likes, p.extras().liked),
        (0, 0, Some(false))
    );

    // While the first one is on its way, the second one waits behind it.
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    let _ = like(&mut p, true);
    p.it.wiki.trouble(Trouble::LoseAfter);
    p.send();
    let _ = like(&mut p, false);
    assert_eq!(p.states(), [WikiState::Sending, WikiState::Waiting]);
    assert_eq!(p.extras().likes, 0);
    p.finish();
    assert_eq!((p.states(), p.extras().liked), (vec![], Some(false)));
}

#[test]
fn stars_of_pages_and_spaces() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    let space = p.it.space;
    let _ = p.change(|store, id, now| store.star(id, true, now));
    let _ = p.change(|store, _, now| store.star_space(space, true, now));
    let starred = |p: &mut Page| {
        let all = p.store().spaces().unwrap();
        (p.extras().starred, all[0].starred)
    };
    assert_eq!(starred(&mut p), (true, Some(true)));
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(starred(&mut p), (true, Some(true)));
    p.it.only(Part::Compare);
    assert_eq!(starred(&mut p), (true, Some(true)));
    // One that is refused doesn't show any more.
    p.it.wiki.trouble(Trouble::Refuse(403, "no"));
    let _ = p.change(|store, _, now| store.star_space(space, false, now));
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::NotAllowed)]);
    assert_eq!(starred(&mut p), (true, Some(true)));
    // The same as it is takes that away.
    let _ = p.change(|store, _, now| store.star_space(space, true, now));
    assert_eq!(p.states(), []);
}

/// The status makes a version of my own, below the words that I didn't publish.
#[test]
fn status_during_a_draft() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    p.write(&["a", "mine"]);
    let undo = p.change(|store, id, now| store.set_status(id, Some(&status("Busy")), now));
    p.publish();
    assert_eq!(p.extras().status, Some(status("Busy")));
    p.send();
    p.assert_done();
    assert_eq!(
        (p.site(), p.versions()),
        (vec!["a".into(), "mine".into()], 3)
    );
    assert_eq!(p.extras().status, Some(status("Busy")));
    p.write(&["a", "mine", "more"]);
    let _ = p.undo(&undo);
    p.send();
    assert_eq!((p.extras().status, p.versions()), (None, 4));
    p.publish();
    p.send();
    p.assert_done();
    assert_eq!(p.site(), ["a", "mine", "more"]);
}

/// A page that was never published.
fn new_page() -> Page {
    let it = setup();
    let text = json!({"representation": "atlas_doc_format", "value": doc(&["a"]).to_string()});
    let body = json!({"spaceId": it.space.to_string(), "status": "draft", "title": "New",
        "body": text});
    let (_, answer) = it.wiki.send("POST /wiki/api/v2/pages", body);
    let id = answer["id"].as_str().unwrap().parse().unwrap();
    let mut p = Page::of(it, id);
    p.it.look_open(id);
    p
}

/// Confluence leaves the status of a draft behind when it is published for the first time.
#[test]
fn status_of_a_new_page() {
    let mut p = new_page();
    let id = p.id;
    let _ = p.change(|store, id, now| store.set_status(id, Some(&status("Busy")), now));
    let _ = p.change(|store, id, now| store.set_emoji(id, Some("1f600"), now));
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.extras().status, Some(status("Busy")));
    p.publish();
    p.send();
    assert_eq!(p.states(), []);
    let line = format!("GET /wiki/rest/api/content/{id}/state?status=current");
    let (_, state) = p.it.wiki.send(&line, Value::Null);
    assert_eq!(state["contentState"]["name"], "Busy");
    let extras = p.extras();
    assert_eq!(
        (extras.status, extras.emoji),
        (Some(status("Busy")), Some("1f600".into()))
    );
}

#[test]
fn another_owner() {
    let mut p = page(&["a"]);
    let home =
        p.it.store()
            .space(p.it.space)
            .unwrap()
            .unwrap()
            .home
            .unwrap();
    let blog = p.it.wiki.blog(p.it.space, "News", doc(&["b"]));
    p.it.only(Part::Changes);
    let now = p.now();
    for id in [home, blog] {
        let set = p.store().set_owner(id, OTHER_ID, now).unwrap();
        assert_eq!(set, Err(NotNow::NoOwner));
    }
    p.write(&["a", "mine"]);
    let id = p.id;
    p.store().set_owner(id, OTHER_ID, now).unwrap().unwrap();
    let owner = |p: &mut Page| p.store().content(id).unwrap().unwrap().owner;
    assert_eq!(owner(&mut p).as_deref(), Some(OTHER_ID));
    // Kim comments between looking and saving, which makes no version.
    let kim = p.kim.clone();
    let line = format!("PUT /wiki/api/v2/pages/{id}");
    p.it.wiki.before(1, &line, move |_| {
        kim.inline_comment(id, "a", "why");
    });
    p.send();
    assert_eq!(
        (p.states(), owner(&mut p).as_deref()),
        (vec![], Some(OTHER_ID))
    );
    assert_eq!(p.on_site()["ownerId"], OTHER_ID);
    let text = p.it.wiki.text(id).to_string();
    assert!(
        text.contains("annotation"),
        "the comment has its place: {text}"
    );
    p.publish();
    p.send();
    p.assert_done();
    assert_eq!(p.site(), ["a", "mine"]);
}

#[test]
fn around_the_title() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    // Someone used the editor in the browser, which has its own.
    let line = format!("POST /wiki/api/v2/pages/{}/properties", p.id);
    p.kim
        .send(&line, json!({"key": "emoji-title-draft", "value": "1f4a1"}));
    let cover = Cover {
        id: "f1".into(),
        position: 40.0,
    };
    let undo = [
        p.change(|store, id, now| store.set_emoji(id, Some("1f600"), now)),
        p.change(|store, id, now| store.set_width(id, true, now)),
        p.change(|store, id, now| store.set_cover(id, Some(&cover), now)),
    ];
    let shown = |p: &mut Page| {
        let it = p.extras();
        (it.emoji, it.wide, it.cover)
    };
    let all = (Some("1f600".to_string()), Some(true), Some(cover));
    assert_eq!(shown(&mut p), all);
    let tree = p.it.store().tree(p.it.space).unwrap();
    let node = tree.rows.iter().find(|it| it.id == p.id).unwrap();
    assert_eq!(node.emoji.as_deref(), Some("1f600"));
    p.send();
    assert_eq!((p.states(), shown(&mut p)), (vec![], all.clone()));
    p.it.forget_direct();
    p.it.only(Part::Extras);
    assert_eq!(shown(&mut p), all, "search says the same");
    for (key, value) in [
        ("emoji-title-published", "1f600"),
        ("emoji-title-draft", "1f600"),
        ("content-appearance-published", "full-width"),
    ] {
        assert_eq!(p.property(key), Some(value.into()), "{key}");
    }
    assert_eq!(p.property("content-appearance-draft"), None);
    let cover = p.property("cover-picture-id-published").unwrap();
    let cover: Value = serde_json::from_str(cover.as_str().unwrap()).unwrap();
    assert_eq!(cover, json!({"id": "f1", "position": 40.0}));

    for it in &undo {
        let _ = p.undo(it);
    }
    p.send();
    assert_eq!(
        (p.states(), shown(&mut p)),
        (vec![], (None, Some(false), None))
    );
    assert_eq!(p.property("emoji-title-published"), None);
    assert_eq!(p.versions(), 1);
}

/// Kim gives it another emoji between reading and writing.
#[test]
fn both_set_an_emoji() {
    let mut p = page(&["a"]);
    let id = p.id;
    let _ = p.change(|store, id, now| store.set_emoji(id, Some("1f600"), now));
    p.send();
    let one = p.it.wiki.send(
        &format!("GET /wiki/api/v2/pages/{id}/properties?key=emoji-title-published"),
        Value::Null,
    );
    let property = one.1["results"][0]["id"].as_str().unwrap().to_string();
    let line = format!("PUT /wiki/api/v2/pages/{id}/properties/{property}");
    let (kim, by_kim) = (p.kim.clone(), line.clone());
    p.it.wiki.before(1, &line, move |_| {
        let body =
            json!({"key": "emoji-title-published", "value": "1f4a1", "version": {"number": 2}});
        assert_eq!(kim.send(&by_kim, body).0, 200);
    });
    let _ = p.change(|store, id, now| store.set_emoji(id, Some("1f601"), now));
    p.send();
    assert_eq!(p.states(), []);
    assert_eq!(p.property("emoji-title-published"), Some("1f601".into()));
}

fn task_doc(state: &str, words: &str) -> Value {
    json!({"type": "doc", "version": 1, "content": [
        {"type": "taskList", "attrs": {"localId": "l"}, "content": [
            {"type": "taskItem", "attrs": {"localId": "t1", "state": state},
                "content": [{"type": "text", "text": "do it"}]},
            {"type": "taskItem", "attrs": {"localId": "t2", "state": "TODO"},
                "content": [{"type": "text", "text": "and this"}]}]},
        {"type": "paragraph", "content": [{"type": "text", "text": words}]}]})
}

fn page_with_tasks() -> Page {
    let it = setup();
    let id = it.wiki.page(it.space, "Plan", task_doc("TODO", "a"));
    let mut p = Page::of(it, id);
    p.it.only(Part::Tasks);
    p
}

impl Page {
    fn tick(&mut self, local: &str, done: bool) -> Undo {
        self.change(|store, id, now| store.tick_task(id, local, done, now))
    }

    fn done_there(&self) -> Vec<bool> {
        states_in(&self.it.wiki.text(self.id))
    }
}

fn states_in(doc: &Value) -> Vec<bool> {
    let all = doc["content"][0]["content"].as_array().unwrap().iter();
    all.map(|it| it["attrs"]["state"] == "DONE").collect()
}

#[test]
fn tick_during_a_draft() {
    let mut p = page_with_tasks();
    let id = p.id;
    p.write_doc(task_doc("TODO", "a and more"));
    let undo = p.tick("t1", true);
    let shown = |p: &mut Page| states_in(&p.store().shown(id).unwrap().unwrap().doc);
    assert_eq!(shown(&mut p), [true, false]);
    let tasks = |p: &mut Page| -> Vec<bool> {
        p.store()
            .tasks()
            .unwrap()
            .iter()
            .map(|it| it.done)
            .collect()
    };
    assert_eq!(tasks(&mut p), [true, false]);
    // Also in a publish that waits behind it.
    p.publish();
    assert_eq!(shown(&mut p), [true, false]);
    p.send();
    p.assert_done();
    assert_eq!((p.done_there(), p.versions()), (vec![true, false], 3));
    assert!(p.it.wiki.text(id).to_string().contains("a and more"));
    assert_eq!(tasks(&mut p), [true, false]);

    // Kim did it already: another tick would make a version.
    let _ = p.undo(&undo);
    let line = format!(
        "PUT /wiki/api/v2/tasks/{}",
        p.store().tasks().unwrap()[0].id
    );
    p.kim.send(&line, json!({"status": "incomplete"}));
    let before = p.versions();
    p.send();
    assert_eq!((p.states(), p.versions()), (vec![], before));
    assert_eq!(p.done_there(), [false, false]);
}

#[test]
fn task_that_is_gone() {
    let mut p = page_with_tasks();
    p.kim.publish(p.id, doc(&["nothing to do"]));
    let _ = p.tick("t1", true);
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::NoTask)]);
    let all = Why::NoTask.to_string();
    assert_eq!(all, "This action item isn't on the page any more");
}

/// Undoing one that was stopped takes it away, and what waited behind it goes.
#[test]
fn undo_what_was_stopped() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    let undo = p.change(|store, id, now| store.set_status(id, Some(&status("Busy")), now));
    let _ = p.label(&["x"], &[]);
    p.it.wiki.trouble_at("/state", Trouble::Refuse(400, "no"));
    p.send();
    assert_eq!(
        p.states(),
        [
            WikiState::Refused(Why::Said("no".into())),
            WikiState::Waiting
        ]
    );
    assert_eq!(p.extras().status, None);
    let _ = p.undo(&undo);
    p.send();
    assert_eq!((p.states(), p.labels_there()), (vec![], vec!["x".into()]));
    assert_eq!(p.versions(), 1);

    // Another value takes its place in the queue.
    let _ = p.change(|store, id, now| store.set_status(id, Some(&status("Busy")), now));
    let _ = p.label(&["y"], &[]);
    p.it.wiki.trouble_at("/state", Trouble::Refuse(400, "no"));
    p.send();
    let _ = p.change(|store, id, now| store.set_status(id, Some(&status("Done")), now));
    let steps: Vec<String> = p
        .store()
        .edits()
        .unwrap()
        .into_iter()
        .map(|it| it.step)
        .collect();
    assert_eq!(steps, ["status", "label"]);
    p.send();
    p.send();
    assert_eq!(
        (p.states(), p.extras().status),
        (vec![], Some(status("Done")))
    );
}

#[test]
fn watching() {
    let mut p = page(&["a"]);
    let space = p.it.space;
    p.it.wiki.label(p.id, "é");
    let there = |p: &Page, what: &str| {
        let line = format!("GET /wiki/rest/api/user/watch/{what}");
        p.it.wiki.send(&line, Value::Null).1["watching"] == true
    };
    let page = Watched::Content(p.id);
    let label = Watched::Label("é".into());
    for watched in [&page, &Watched::Space(space), &label] {
        assert_eq!(p.store().watching(watched).unwrap(), None);
        let _ = p.change(|store, _, now| store.watch(watched, false, now));
        let undo = p.change(|store, _, now| store.watch(watched, true, now));
        assert_eq!(p.store().watching(watched).unwrap(), Some(true));
        assert_eq!(p.states().len(), 1);
        p.send();
        assert_eq!(p.states(), []);
        let content = format!("content/{}", p.id);
        let at = match watched {
            Watched::Content(_) => &content,
            Watched::Space(_) => "space/AB",
            Watched::Label(_) => "label/%C3%A9",
        };
        assert!(there(&p, at), "{at}");
        let _ = p.undo(&undo);
        p.send();
        assert!(!there(&p, at), "{at}");
    }
    // One label that nothing has doesn't hold up the others.
    let watch = |p: &mut Page, name: &str| {
        p.change(|store, _, now| store.watch(&Watched::Label(name.into()), true, now))
    };
    let _ = watch(&mut p, "nothing");
    let _ = watch(&mut p, "é");
    p.send();
    assert_eq!(p.states(), [WikiState::Refused(Why::NoLabel)]);
    assert!(there(&p, "label/%C3%A9"));
}

#[test]
fn watcher_added() {
    let mut p = page(&["a"]);
    p.it.only(Part::Compare);
    let id = p.id;
    let space = p.it.store().space(p.it.space).unwrap().unwrap();
    assert!(space.may_administer());
    let undo = p.change(|store, id, now| store.set_watcher(id, OTHER_ID, true, now));
    let asked = |p: &Page| crate::wiki::calls::watch::watchers(&p.it.wiki.client(), id).unwrap();
    let there = asked(&p);
    assert_eq!(there, [ACCOUNT_ID]);
    let shown = p.store().watchers(id, &there, ACCOUNT_ID).unwrap();
    assert_eq!(shown, [ACCOUNT_ID, OTHER_ID]);
    p.send();
    assert_eq!((p.states(), asked(&p).len()), (vec![], 2));
    let _ = p.undo(&undo);
    p.send();
    assert_eq!(asked(&p), [ACCOUNT_ID]);

    // Someone else doesn't see the button, and is refused.
    let space = crate::wiki::calls::spaces::one(&p.kim.client(), p.it.space).unwrap();
    assert!(!space.may_administer());
    let line = format!("POST /wiki/rest/api/user/watch/content/{id}?accountId={ACCOUNT_ID}");
    assert_eq!(p.kim.send(&line, json!({})).0, 403);
}

#[test]
fn watcher_of_a_space() {
    let mut p = page(&["a"]);
    let space = p.it.space;
    let key = p.it.store().space(space).unwrap().unwrap().key;
    let asked =
        |p: &Page| crate::wiki::calls::watch::watchers_of_space(&p.it.wiki.client(), &key).unwrap();
    let before = asked(&p);
    let undo = p.change(|store, _, now| store.set_watcher(space, OTHER_ID, true, now));
    let shown = p.store().watchers(space, &before, ACCOUNT_ID).unwrap();
    assert!(shown.contains(&OTHER_ID.to_string()));
    p.send();
    assert_eq!((p.states(), asked(&p).len()), (vec![], before.len() + 1));
    let _ = p.undo(&undo);
    p.send();
    assert_eq!(asked(&p), before);
}

fn new_cover(p: &mut Page) -> Undo {
    let (id, now) = (p.id, p.now());
    let file = (
        "header.png",
        crate::wiki::edits::FileBytes::Here(b"picture"),
    );
    let done = p.store().set_new_cover(id, file, 30., now);
    done.unwrap().unwrap()
}

#[test]
fn new_header_picture() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    let undo = new_cover(&mut p);
    let waiting = p.extras().cover.unwrap();
    assert!(crate::edits::mark_in(&waiting.id).is_some());
    // Moved while it waits.
    let moved = Cover {
        position: 60.,
        ..waiting.clone()
    };
    let _ = p.change(|store, id, now| store.set_cover(id, Some(&moved), now));
    p.send();
    assert_eq!(p.states(), []);
    let id = p.id;
    let file = p.store().files(id).unwrap().remove(0);
    let there = p.property("cover-picture-id-published").unwrap();
    let there: Value = serde_json::from_str(there.as_str().unwrap()).unwrap();
    assert_eq!(there, json!({"id": file.media, "position": 60.0}));
    // A dialog that was open all the time still has the temporary id.
    let _ = p.change(|store, id, now| store.set_cover(id, Some(&waiting), now));
    p.send();
    let there = p.property("cover-picture-id-published").unwrap();
    assert!(there.as_str().unwrap().contains(&file.media));
    let _ = p.undo(&undo);
    p.send();
    assert_eq!(p.property("cover-picture-id-published"), None);
}

/// Neither the picture nor its place goes out.
#[test]
fn header_picture_taken_back() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    let undo = new_cover(&mut p);
    let _ = p.undo(&undo);
    assert_eq!(p.states(), []);
    // The same by "Undo" on the file that was refused.
    let _ = new_cover(&mut p);
    let file = p.store().edits().unwrap().remove(0);
    assert_eq!(file.step, "file");
    p.store().drop_edit(file.id).unwrap().unwrap();
    assert_eq!((p.states(), p.extras().cover), (vec![], None));
    p.send();
    let id = p.id;
    assert!(p.store().files(id).unwrap().is_empty());
}

/// Whether everyone sees a file that is on the page.
fn shows_a_real_cover(p: &mut Page) -> bool {
    let id = p.id;
    let files = p.store().files(id).unwrap();
    let there = p.property("cover-picture-id-published").unwrap();
    let there: Value = serde_json::from_str(there.as_str().unwrap()).unwrap();
    files.iter().any(|it| there["id"] == *it.media)
}

/// "Undo" brings back a picture whose file was on its way out of the queue.
#[test]
fn header_picture_and_undo() {
    for by_another in [false, true] {
        let mut p = page(&["a"]);
        p.it.look_open(p.id);
        let _ = new_cover(&mut p);
        let undo = match by_another {
            true => new_cover(&mut p),
            false => p.change(|store, id, now| store.set_cover(id, None, now)),
        };
        let _ = p.undo(&undo);
        p.send();
        assert_eq!(p.states(), []);
        assert!(shows_a_real_cover(&mut p), "{by_another}");
        let id = p.id;
        assert_eq!(p.store().files(id).unwrap().len(), 1);
    }
}

/// The new one goes behind its own file, wherever the old one stopped.
#[test]
fn header_picture_after_a_refused_one() {
    for step in ["cover", "file"] {
        let mut p = page(&["a"]);
        p.it.look_open(p.id);
        let _ = new_cover(&mut p);
        let all = p.store().edits().unwrap();
        let stopped = all.iter().find(|it| it.step == step).unwrap();
        let refused = WikiState::Refused(Why::NotAllowed);
        p.store().stop_edit(stopped.id, &refused).unwrap();
        // The file of a refused cover arrives.
        p.send();
        assert_eq!(p.states()[0], refused);
        let _ = new_cover(&mut p);
        p.send();
        assert_eq!(p.states(), [], "{step}");
        assert!(shows_a_real_cover(&mut p), "{step}");
    }
}

#[test]
fn header_picture_that_is_gone() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    let _ = new_cover(&mut p);
    let undo = p.change(|store, id, now| store.set_cover(id, None, now));
    p.store().db.execute("DELETE FROM new_file", []).unwrap();
    let now = p.now();
    assert!(p.store().undo(&undo, now).unwrap() == Err(NotNow::NoPicture));
    assert_eq!(p.states(), []);
}

#[test]
fn level_of_a_page() {
    let mut p = page(&["a"]);
    let id = p.id;
    let set = |p: &mut Page, to| {
        p.change(|store, id, now| store.set_classification(id, Some("level-1"), to, now))
    };
    let undo = set(&mut p, Some("level-2"));
    assert_eq!(
        p.store().classification(id).unwrap(),
        Some(Some("level-2".into()))
    );
    p.send();
    assert_eq!(
        p.states(),
        [WikiState::Refused(Why::NotAllowed)],
        "a free plan"
    );
    p.it.wiki.plan(Plan::Paid);
    let _ = set(&mut p, Some("level-2"));
    p.send();
    assert_eq!(p.states(), []);
    let client = p.it.wiki.client();
    let there = || {
        classification::of(&client, crate::wiki::Kind::Page, id)
            .unwrap()
            .id
    };
    assert_eq!(there(), "level-2");
    let _ = p.undo(&undo);
    p.send();
    assert_eq!(there(), "level-1");
    let _ = set(&mut p, Some("level-2"));
    let _ = set(&mut p, None);
    p.send();
    assert_eq!((there(), p.states()), ("level-1".into(), vec![]));
    assert_eq!(classification::levels(&client).unwrap().len(), 2);
}

#[test]
fn answer_lost() {
    type Act = fn(&mut Store, u64, bool, DateTime<Utc>) -> Changed;
    let on = |act: Act, to: bool| {
        move |p: &mut Page| {
            let _ = p.change(|store, id, now| act(store, id, to, now));
        }
    };
    let all: [(&str, Act); 13] = [
        ("/label", |store, id, on, now| match on {
            true => store.set_labels(id, &["x"], &[], now),
            false => store.set_labels(id, &[], &["x"], now),
        }),
        ("/favourite/", |store, id, on, now| store.star(id, on, now)),
        ("/like/", |store, id, on, now| store.like(id, on, now)),
        ("/user/watch/", |store, id, on, now| {
            store.watch(&Watched::Content(id), !on, now)
        }),
        ("/user/watch/", |store, id, on, now| {
            store.set_watcher(id, OTHER_ID, on, now)
        }),
        ("PUT /wiki/rest/api/content/", |store, id, on, now| {
            let status = status("Busy");
            store.set_status(id, on.then_some(&status), now)
        }),
        ("POST /wiki/api/v2/pages/", |store, id, on, now| {
            store.set_emoji(id, on.then_some("1f600"), now)
        }),
        ("/favourite/", |store, id, on, now| {
            let space = store.content(id)?.unwrap().space;
            store.star_space(space, on, now)
        }),
        ("/properties", |store, id, on, now| {
            store.set_width(id, on, now)
        }),
        ("/properties", |store, id, on, now| {
            let cover = Cover {
                id: "f1".into(),
                position: 40.0,
            };
            store.set_cover(id, on.then_some(&cover), now)
        }),
        ("/user/watch/space/", |store, id, on, now| {
            let space = store.content(id)?.unwrap().space;
            store.watch(&Watched::Space(space), on, now)
        }),
        ("/user/watch/label/", |store, _, on, now| {
            store.watch(&Watched::Label("used".into()), on, now)
        }),
        ("/classification-level", |store, id, on, now| {
            let to = if on { "level-2" } else { "level-1" };
            store.set_classification(id, None, Some(to), now)
        }),
    ];
    for (sent, act) in all {
        let mut p = page(&["a"]);
        p.it.wiki.plan(Plan::Paid);
        p.kim.label(p.id, "used");
        p.it.look_open(p.id);
        p.lose_answers(sent, on(act, true), on(act, false));
    }
    let mut p = page_with_tasks();
    let tick = |done: bool| {
        move |p: &mut Page| {
            let _ = p.tick("t1", done);
        }
    };
    p.lose_answers("PUT /wiki/api/v2/tasks/", tick(true), tick(false));

    let owner = |person: &'static str| {
        move |p: &mut Page| {
            let (id, now) = (p.id, p.now());
            p.store().set_owner(id, person, now).unwrap().unwrap();
        }
    };
    let line = "PUT /wiki/api/v2/pages/";
    page(&["a"]).lose_answers(line, owner(OTHER_ID), owner(crate::fake_wiki::ACCOUNT_ID));
}

/// Kim comments between looking and saving. The answer of that gets lost, or the request that puts
/// the comment back fails, also after trouble that came before.
#[test]
fn another_owner_and_a_comment() {
    for is_answer in [true, false] {
        owner_and_comment(is_answer);
    }
}

fn owner_and_comment(is_answer: bool) {
    let mut p = page(&["a"]);
    let (id, now) = (p.id, p.now());
    p.store().set_owner(id, OTHER_ID, now).unwrap().unwrap();
    let kim = p.kim.clone();
    let line = format!("PUT /wiki/api/v2/pages/{id}");
    p.it.wiki.before(1, &line, move |_| {
        kim.inline_comment(id, "a", "why");
    });
    if is_answer {
        p.it.wiki.trouble(Trouble::LoseAfter);
    } else {
        p.store()
            .db
            .execute("UPDATE edit SET tries = 5", [])
            .unwrap();
        p.it.wiki
            .after(1, &line, |wiki| wiki.trouble(Trouble::Refuse(500, "no")));
    }
    p.send();
    p.it.restart();
    p.finish();
    assert_eq!(p.states(), []);
    assert_eq!(p.on_site()["ownerId"], OTHER_ID);
    let text = p.it.wiki.text(id).to_string();
    assert!(text.contains("annotation"), "{text}");
}

/// Of the two properties of a draft, only the first one arrives.
#[test]
fn emoji_of_a_draft_and_a_lost_request() {
    let mut p = new_page();
    let _ = p.change(|store, id, now| store.set_emoji(id, Some("1f600"), now));
    p.it.wiki.after(1, "POST /wiki/api/v2/pages/", |wiki| {
        wiki.trouble(Trouble::LoseBefore)
    });
    p.send();
    p.it.restart();
    p.finish();
    assert_eq!(p.states(), []);
    for end in ["draft", "published"] {
        let key = format!("emoji-title-{end}");
        assert_eq!(p.property(&key), Some("1f600".into()), "{end}");
    }
}

/// The first publish is there, and its status didn't arrive with it.
#[test]
fn status_of_a_new_page_and_trouble() {
    let line = "PUT /wiki/rest/api/content/";
    for trouble in [Trouble::LoseBefore, Trouble::Refuse(400, "no")] {
        let mut p = new_page();
        let id = p.id;
        let _ = p.change(|store, id, now| store.set_status(id, Some(&status("Busy")), now));
        p.send();
        p.publish();
        p.it.wiki.trouble_at(line, trouble);
        p.send();
        // Someone looks at the page before it is tried again.
        p.it.restart();
        p.it.look_open(id);
        p.finish();
        assert_eq!(p.states(), [], "{trouble:?}");
        let there = p.store().content(id).unwrap().unwrap().status;
        assert_eq!(there, crate::wiki::Life::Current, "{trouble:?}");
        let state = format!("GET {}", &line[4..]);
        let state = format!("{state}{id}/state?status=current");
        let (_, state) = p.it.wiki.send(&state, Value::Null);
        let is_there = state["contentState"]["name"] == "Busy";
        assert_eq!(is_there, matches!(trouble, Trouble::LoseBefore));
    }
}

/// It keeps failing. The page is right enough then, and the next change can go.
#[test]
fn status_of_a_new_page_that_never_arrives() {
    for status_code in [409, 500] {
        let mut p = new_page();
        let _ = p.change(|store, id, now| store.set_status(id, Some(&status("Busy")), now));
        p.send();
        p.publish();
        for _ in 0..12 {
            let trouble = Trouble::Refuse(status_code, "no");
            p.it.wiki.trouble_at("PUT /wiki/rest/api/content/", trouble);
        }
        p.finish();
        p.finish();
        assert_eq!(p.states(), [], "{status_code}");
        let id = p.id;
        let there = p.store().content(id).unwrap().unwrap().status;
        assert_eq!(there, crate::wiki::Life::Current, "{status_code}");
    }
}

/// Confluence counts all who like it, and names only some of them.
#[test]
fn like_of_a_page_that_many_like() {
    let mut p = page(&["a"]);
    p.it.wiki.name_likers(1);
    let line = format!(
        "PUT /wiki/rest/api/relation/like/from/user/current/to/content/{}",
        p.id
    );
    p.kim.send(&line, json!({}));
    p.it.only(Part::Changes);
    p.it.only(Part::Extras);
    let _ = p.change(|store, id, now| store.like(id, true, now));
    assert_eq!(p.extras().likes, 2);
    p.send();
    assert_eq!((p.extras().likes, p.extras().liked), (2, Some(true)));
}

/// The copy is from before Jirst kept the header picture.
#[test]
fn header_picture_of_an_old_copy() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    let sql = "UPDATE content SET data = json_remove(data, '$.extras.wide', '$.extras.cover')
               WHERE id = ?1";
    let id = p.id;
    p.store().db.execute(sql, [id as i64]).unwrap();
    let cover = Cover {
        id: "f1".into(),
        position: 40.0,
    };
    let undo = p.change(|store, id, now| store.set_cover(id, Some(&cover), now));
    assert!(undo.is_empty(), "it would take away the one that is there");
    // Taking it away goes out too, although the copy has none.
    let _ = p.change(|store, id, now| store.set_cover(id, None, now));
    assert_eq!(p.states(), [WikiState::Waiting]);
}

#[test]
fn undo_of_what_was_not_known() {
    let mut p = page(&["a"]);
    p.it.look_open(p.id);
    let id = p.id;
    let _ = p.change(|store, id, now| store.set_emoji(id, Some("1f600"), now));
    p.send();
    // The copy has the page, and not yet what is around it.
    let sql = "UPDATE content SET data = json_set(data, '$.extras', NULL) WHERE id = ?1";
    p.store().db.execute(sql, [id as i64]).unwrap();
    assert!(p.store().content(id).unwrap().unwrap().extras.is_none());
    let undo = p.change(|store, id, now| store.set_emoji(id, Some("1f4a1"), now));
    assert!(undo.is_empty(), "it would take the emoji away");
    assert_eq!(p.states(), [WikiState::Waiting], "the change itself goes");
    let undo = p.label(&["x"], &[]);
    assert!(undo.is_empty());
}
