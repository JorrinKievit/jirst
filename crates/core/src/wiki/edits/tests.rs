use chrono::TimeDelta;
use serde_json::json;
use ureq::http::Method;

use super::*;
use crate::{
    fake_wiki::{ACCOUNT_ID, FakeWiki, Plan, Trouble, doc},
    wiki::{
        calls::{V1, V2},
        layers::{close, editor, store},
        sync::{
            Part,
            tests::{Setup, setup},
        },
    },
};

/// Stands in for the step of C26, which goes between two publishes.
pub(super) struct Restrict;

impl Step for Restrict {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let path = format!("{V2}/pages/{}/restriction-state", edit.content);
        let body = json!({"state": "EDIT_RESTRICTED"});
        to.write(edit, Method::PUT, &path, &body)?;
        Ok(Next::Done)
    }

    fn arrived(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(Arrived::Unknown)
    }
}

pub(super) struct Label;

impl Step for Label {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let path = format!("{V1}/content/{}/label", edit.content);
        let body = json!([{"prefix": "global", "name": edit.about}]);
        to.write(edit, Method::POST, &path, &body)?;
        Ok(Next::Done)
    }

    fn arrived(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Arrived, Halt> {
        Ok(Arrived::NotYet)
    }
}

/// A page of the site and what happens to it here.
pub(in crate::wiki) struct Page {
    pub it: Setup,
    pub id: u64,
    pub kim: FakeWiki,
}

pub(in crate::wiki) fn page(paragraphs: &[&str]) -> Page {
    let it = setup();
    let id = it.wiki.page(it.space, "Plan", doc(paragraphs));
    Page::of(it, id)
}

pub(in crate::wiki) fn live_doc(paragraphs: &[&str]) -> Page {
    let it = setup();
    let text = json!({"representation": "atlas_doc_format", "value": doc(paragraphs).to_string()});
    let body = json!({"spaceId": it.space.to_string(), "status": "current", "title": "Plan",
        "subtype": "live", "body": text});
    let (_, answer) = it.wiki.send("POST /wiki/api/v2/pages", body);
    let id = answer["id"].as_str().unwrap().parse().unwrap();
    Page::of(it, id)
}

impl Page {
    fn of(mut it: Setup, id: u64) -> Page {
        it.settle();
        let kim = it.wiki.other_person();
        it.wiki.forget_requests();
        Page { it, id, kim }
    }

    pub fn store(&mut self) -> &mut Store {
        &mut self.it.syncer.store
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.it.syncer.now()
    }

    /// Opens the editor, makes this of the text, and closes it.
    pub fn write_doc(&mut self, doc: Value) {
        self.write_titled(None, doc);
    }

    pub fn write_titled(&mut self, title: Option<&str>, doc: Value) {
        let (id, now) = (self.id, self.now());
        let act = |all: &mut Vec<_>, site: Option<&Text>| {
            let on = match all.last() {
                Some(crate::wiki::Layer { text, .. }) => text.clone(),
                None => site.unwrap().clone(),
            };
            let title = title.map_or(on.title.clone(), String::from);
            let text = Text {
                title,
                doc,
                version: None,
            };
            store(all, site, editor(id, Some(on), text, now));
            close(all, site);
        };
        self.store().change_layers(id, act).unwrap();
    }

    pub fn write(&mut self, paragraphs: &[&str]) {
        self.write_doc(doc(paragraphs));
    }

    pub fn publish(&mut self) -> i64 {
        let (id, now) = (self.id, self.now());
        self.store().publish(id, "", now).unwrap().unwrap()
    }

    /// Writes this and publishes it.
    pub fn put(&mut self, paragraphs: &[&str]) -> i64 {
        self.write(paragraphs);
        self.publish()
    }

    pub fn add(&mut self, step: &str, about: &str) -> Option<i64> {
        let (id, now) = (self.id, self.now());
        self.store()
            .add_edit(id, (step, about), json!({}), now)
            .unwrap()
    }

    pub fn send(&mut self) {
        self.it.syncer.send_edits().unwrap();
    }

    /// The same, when it can't reach anything.
    pub fn send_in_vain(&mut self) -> Halt {
        self.it.syncer.send_edits().unwrap_err()
    }

    pub fn wait(&mut self, minutes: i64) {
        self.it.syncer.ahead += TimeDelta::minutes(minutes);
    }

    /// Sends until nothing waits for a time any more.
    pub fn finish(&mut self) {
        for _ in 0..6 {
            self.send();
            self.wait(3);
        }
    }

    pub fn site(&self) -> Vec<String> {
        paragraphs(&self.it.wiki.text(self.id))
    }

    pub fn title(&self) -> String {
        self.on_site()["title"].as_str().unwrap().into()
    }

    pub fn on_site(&self) -> Value {
        let line = format!("GET /wiki/api/v2/pages/{}", self.id);
        self.it.wiki.send(&line, Value::Null).1
    }

    pub fn versions(&self) -> usize {
        self.on_site()["version"]["number"].as_u64().unwrap() as usize
    }

    pub fn states(&mut self) -> Vec<WikiState> {
        let all = self.store().edits().unwrap();
        all.into_iter().map(|it| it.state).collect()
    }

    /// What this person wrote and didn't publish, or nothing.
    pub fn draft(&mut self) -> Option<Text> {
        let id = self.id;
        let all = self.store().layers(id).unwrap();
        all.last().map(|it| it.text.clone())
    }

    pub fn draft_words(&mut self) -> Option<Vec<String>> {
        self.draft().map(|it| paragraphs(&it.doc))
    }

    /// Everything went out, and nothing is left here.
    pub fn assert_done(&mut self) {
        assert_eq!(self.states(), []);
        assert_eq!(self.draft_words(), None);
        let id = self.id;
        let copy = self.store().text(id).unwrap().unwrap();
        assert_eq!(paragraphs(&copy.doc), self.site());
        assert_eq!(copy.version.unwrap().number as usize, self.versions());
    }

    /// The texts that were published, in the order in which they went out.
    pub fn puts(&self) -> usize {
        let line = format!("PUT /wiki/api/v2/pages/{}", self.id);
        self.it.asked(&line).len()
    }
}

pub(in crate::wiki) fn paragraphs(doc: &Value) -> Vec<String> {
    crate::adf::content(doc)
        .iter()
        .map(|it| crate::adf::plain(&json!({"type": "doc", "content": [it]})))
        .map(|it| it.trim().into())
        .collect()
}

#[test]
fn two_labels_offline() {
    let mut p = page(&["a"]);
    p.add("label", "one").unwrap();
    p.add("label", "two").unwrap();
    // The same again takes the place of the one that waits.
    p.add("label", "two").unwrap();
    assert_eq!(p.states().len(), 2);
    p.kim.label(p.id, "three");
    p.send();
    assert_eq!(p.states(), []);
    p.it.only(Part::Extras);
    let id = p.id;
    let page = p.store().content(id).unwrap().unwrap();
    let mut labels = page.extras.unwrap().labels;
    labels.sort();
    assert_eq!(labels, ["one", "three", "two"]);
}

/// Another account has another file, and a token of someone else never sends these.
#[test]
fn signing_out_and_in() {
    let mut p = page(&["a"]);
    p.put(&["a", "b"]);
    let account = crate::model::Account {
        account_id: "70121:someone".into(),
        display_name: "Someone".into(),
    };
    p.it.wiki.sign_out();
    p.it.syncer.way.site = crate::wiki::WikiAsk::new(p.kim.client(), &account);
    let halt = p.send_in_vain();
    assert!(matches!(halt, Halt::Asked(crate::wiki::Asked::SignIn)));
    assert_eq!((p.site(), p.puts()), (vec!["a".to_string()], 0));
}

/// Confluence has trouble with one page. The others go on, and it waits longer each time.
#[test]
fn one_bad_page() {
    let mut p = page(&["a"]);
    let other = p.it.wiki.page(p.it.space, "Other", doc(&["x"]));
    p.it.only(Part::Changes);
    p.put(&["a", "b"]);
    let (first, now) = (p.id, p.now());
    p.store().rename(other, "Better", now).unwrap().unwrap();
    let line = format!("GET /wiki/api/v2/pages/{first}");
    p.it.wiki.trouble_at(&line, Trouble::Refuse(500, "oops"));
    p.send();
    let all = p.store().edits().unwrap();
    assert_eq!((all.len(), all[0].content, all[0].tries), (1, first, 1));
    assert_eq!(p.store().content(other).unwrap().unwrap().title, "Better");
    p.send();
    assert_eq!(p.puts(), 0, "not before its time");
    assert!(p.it.syncer.edits_due().unwrap() > Duration::from_secs(1));
    p.wait(1);
    p.send();
    p.assert_done();
}

#[test]
fn rename_and_back() {
    let mut p = page(&["a"]);
    let (id, now) = (p.id, p.now());
    p.store().rename(id, "Better", now).unwrap().unwrap();
    assert_eq!(p.store().shown(id).unwrap().unwrap().title, "Better");
    assert_eq!(p.store().rename(id, "Plan", now).unwrap(), None);
    assert_eq!(p.states(), []);

    // The answer gets lost, and the process stops.
    p.store().rename(id, "Better", now).unwrap().unwrap();
    p.it.wiki.trouble(Trouble::LoseAfter);
    p.send();
    assert_eq!(p.states(), [WikiState::Sending]);
    p.it.restart();
    p.wait(1);
    p.send();
    assert_eq!((p.title(), p.versions()), ("Better".into(), 2));
    p.assert_done();

    // Nothing arrives, so it goes again, and not before it can't come any more.
    p.store().rename(id, "Best", now).unwrap().unwrap();
    p.it.wiki.trouble(Trouble::LoseBefore);
    p.send();
    p.wait(1);
    p.send();
    assert_eq!(p.title(), "Better");
    p.finish();
    assert_eq!((p.title(), p.versions()), ("Best".into(), 3));
}

/// Going back to the title that the page has lets what waits behind it go.
#[test]
fn rename_that_was_stopped() {
    let mut p = page(&["a"]);
    let (id, now) = (p.id, p.now());
    p.store().rename(id, "Better", now).unwrap().unwrap();
    p.add("label", "one").unwrap();
    p.it.wiki.trouble_at("/title", Trouble::Refuse(400, "no"));
    p.send();
    let refused = WikiState::Refused(Why::Said("no".into()));
    assert_eq!(p.states(), [refused, WikiState::Waiting]);
    assert_eq!(p.store().rename(id, "Plan", now).unwrap(), None);
    p.send();
    assert_eq!((p.states(), p.title()), (vec![], "Plan".into()));

    // Theirs is good too, or a third one is.
    for (theirs, answer) in [("Theirs", "Theirs"), ("Again", "Third")] {
        p.store().rename(id, "Mine", now).unwrap().unwrap();
        rename_on_site(&p, theirs);
        p.send();
        assert_eq!(p.states(), [WikiState::Conflict]);
        p.store().rename(id, answer, now).unwrap();
        p.send();
        assert_eq!((p.states(), p.title()), (vec![], answer.into()));
        p.it.only(Part::Changes);
    }

    // They changed it once more before the answer, and that is in the copy.
    p.store().rename(id, "Mine", now).unwrap().unwrap();
    rename_on_site(&p, "Theirs");
    p.send();
    rename_on_site(&p, "Newer");
    p.it.only(Part::Changes);
    p.store().rename(id, "Theirs", now).unwrap().unwrap();
    p.send();
    assert_eq!(p.states(), [WikiState::Conflict]);
    p.store().rename(id, "Theirs", now).unwrap().unwrap();
    p.send();
    assert_eq!((p.states(), p.title()), (vec![], "Theirs".into()));
}

/// The second one was made for after the first, and that never comes.
#[test]
fn two_renames_and_a_stopped_one() {
    for last in ["C", "D"] {
        let mut p = page(&["a"]);
        let (id, now) = (p.id, p.now());
        p.store().rename(id, "B", now).unwrap().unwrap();
        p.add("label", "one").unwrap();
        p.store().rename(id, "C", now).unwrap().unwrap();
        p.it.wiki.trouble_at("/title", Trouble::Refuse(400, "no"));
        p.send();
        assert!(matches!(p.states()[..], [WikiState::Refused(_), _, _]));
        p.store().rename(id, last, now).unwrap();
        for _ in 0..3 {
            p.send();
        }
        assert_eq!((p.states(), p.title()), (vec![], last.into()));
    }
}

/// A row that can't be read holds up its own page, and so does a text.
#[test]
fn unreadable_edit() {
    for column in ["data", "progress"] {
        let mut p = page(&["a"]);
        let other = p.it.wiki.page(p.it.space, "Other", doc(&["x"]));
        p.it.only(Part::Changes);
        let edit = p.put(&["a", "b"]);
        let now = p.now();
        p.store().rename(other, "Better", now).unwrap().unwrap();
        let sql = format!("UPDATE edit SET {column} = x'7b' WHERE id = {edit}");
        let change = p.store().change().unwrap();
        change.execute_batch(&sql).unwrap();
        change.commit().unwrap();
        assert!(p.it.syncer.edits_due().is_some());
        p.send();
        assert_eq!(p.store().content(other).unwrap().unwrap().title, "Better");
        assert_eq!(p.puts(), 0, "{column}");
        assert_eq!(p.states(), [WikiState::Refused(Why::Unreadable)]);

        // New texts of both still come in.
        p.kim.publish(p.id, doc(&["a", "kim"]));
        p.kim.publish(other, doc(&["x", "kim"]));
        p.it.only(Part::Changes);
        p.it.only(Part::Texts);
        for id in [p.id, other] {
            let text = p.store().text(id).unwrap().unwrap();
            assert_eq!(paragraphs(&text.doc)[1], "kim", "{column}");
        }
        p.store().drop_edit(edit).unwrap().unwrap();
        assert_eq!(p.states(), []);
        assert_eq!(p.draft_words().unwrap(), ["a", "b", "kim"]);
    }
}

#[test]
fn both_rename() {
    let mut p = page(&["a"]);
    let (id, now) = (p.id, p.now());
    let edit = p.store().rename(id, "Mine", now).unwrap().unwrap();
    rename_on_site(&p, "Theirs");
    p.send();
    assert_eq!(p.states(), [WikiState::Conflict]);
    assert_eq!(p.title(), "Theirs");
    let data = p.store().edit(edit).unwrap().unwrap().data;
    assert_eq!(data["theirs"], "Theirs");
    p.store().retry(edit).unwrap();
    p.send();
    assert_eq!(p.title(), "Mine");
    p.assert_done();
}

pub(in crate::wiki) fn rename_on_site(p: &Page, title: &str) {
    let line = format!("PUT /wiki/api/v2/pages/{}/title", p.id);
    let body = json!({"status": "current", "title": title});
    assert_eq!(p.kim.send(&line, body).0, 200);
}

#[test]
fn renaming_a_blog_post() {
    let mut it = setup();
    let id = it.wiki.blog(it.space, "Plan", doc(&["a"]));
    it.settle();
    let mut p = Page {
        kim: it.wiki.other_person(),
        it,
        id,
    };
    let now = p.now();
    p.store().rename(id, "News", now).unwrap().unwrap();
    p.send();
    assert_eq!(p.states(), []);
    let line = format!("GET /wiki/api/v2/blogposts/{id}");
    assert_eq!(p.it.wiki.send(&line, Value::Null).1["title"], "News");
    assert_eq!(p.site(), ["a"]);
}

/// What someone else put in the queue isn't there for a restriction that nobody can look up.
#[test]
fn nobody_can_tell() {
    let mut p = page(&["a"]);
    p.it.wiki.plan(Plan::Paid);
    let id = p.add("restrict", "").unwrap();
    p.it.wiki.trouble(Trouble::LoseAfter);
    p.send();
    p.wait(1);
    p.send();
    assert_eq!(p.states(), [WikiState::Unsure]);
    assert_eq!(ACCOUNT_ID, p.it.syncer.way.site.account_id());
    p.store().drop_edit(id).unwrap().unwrap();
    assert_eq!(p.states(), []);
}
