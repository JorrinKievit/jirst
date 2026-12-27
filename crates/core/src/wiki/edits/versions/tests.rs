use super::*;
use crate::{
    fake_wiki::{ACCOUNT_ID, OTHER_ID, Trouble, doc},
    wiki::{
        calls::versions,
        edits::tests::{Page, page},
        sync::Part,
    },
};

/// One, two and three, the last by Kim.
fn three() -> Page {
    let mut it = page(&["one"]);
    it.it.wiki.publish(it.id, doc(&["two"]));
    it.kim.publish(it.id, doc(&["three"]));
    it.it.only(Part::Changes);
    it
}

impl Page {
    fn made(&self) -> Vec<Published> {
        let client = self.it.wiki.client();
        let all = versions::of(&client, crate::wiki::Kind::Page, self.id);
        all.unwrap().all
    }

    fn version_of(&self, number: u64) -> Published {
        let all = self.made().into_iter();
        let mut all = all.filter(|it| it.version.number == number);
        all.next().unwrap()
    }

    fn restore(&mut self, number: u64) -> i64 {
        let (id, now, old) = (self.id, self.now(), self.version_of(number).version);
        let seen = self.made()[0].version.at;
        let done = self.store().restore_version(id, old, (seen, "Back"), now);
        done.unwrap().unwrap()
    }

    fn delete_version(&mut self, number: u64) {
        let (id, now, old) = (self.id, self.now(), self.version_of(number));
        let seen = self.made()[0].version.at;
        let done = self.store().delete_version(id, &old, seen, now);
        done.unwrap().unwrap();
    }

    fn asked_to_restore(&self) -> usize {
        let line = format!("POST /wiki/rest/api/content/{}/version", self.id);
        self.it.asked(&line).len()
    }

    /// The texts of all versions, the oldest first.
    fn texts(&self) -> Vec<String> {
        let client = self.it.wiki.client();
        let from = DateTime::<Utc>::MIN_UTC;
        let all = versions::since(&client, crate::wiki::Kind::Page, self.id, from).unwrap();
        let words = |it: &Text| crate::adf::plain(&it.doc).trim().to_string();
        all.iter().rev().map(|it| words(&it.1)).collect()
    }
}

#[test]
fn restore() {
    let mut it = three();
    it.restore(1);
    it.finish();
    it.assert_done();
    assert_eq!(it.site(), ["one"]);
    assert_eq!(it.versions(), 4);
    let newest = it.version_of(4);
    assert_eq!(
        (&*newest.comment, newest.by.as_deref()),
        ("Back", Some(ACCOUNT_ID))
    );
    // What is there already makes no version, though Confluence would.
    it.restore(1);
    it.finish();
    it.assert_done();
    assert_eq!((it.versions(), it.asked_to_restore()), (4, 1));
}

#[test]
fn restore_while_someone_publishes() {
    let mut it = three();
    let edit = it.restore(1);
    it.kim.publish(it.id, doc(&["four"]));
    it.send();
    assert_eq!(it.states(), [WikiState::Refused(Why::NewerVersion)]);
    assert_eq!((it.site(), it.asked_to_restore()), (vec!["four".into()], 0));
    // Someone who chooses to goes over it.
    it.store().retry(edit).unwrap();
    it.finish();
    it.assert_done();
    assert_eq!(it.site(), ["one"]);
}

/// What this person saw counts, and not what the copy has by then.
#[test]
fn restore_over_what_someone_saw() {
    // Sync brought a version of Kim while this person wrote a comment.
    let mut it = three();
    let (id, old, seen) = (it.id, it.version_of(1).version, it.version_of(3).version.at);
    it.kim.publish(id, doc(&["four"]));
    it.it.look_open(id);
    let now = it.now();
    let done = it.store().restore_version(id, old, (seen, ""), now);
    done.unwrap().unwrap();
    it.send();
    assert_eq!(it.states(), [WikiState::Refused(Why::NewerVersion)]);
    assert_eq!(it.site(), ["four"]);

    // The list had Kim's version before the copy did.
    let mut it = three();
    it.kim.publish(it.id, doc(&["four"]));
    it.delete_version(3);
    it.restore(1);
    it.finish();
    it.assert_done();
    assert_eq!(it.site(), ["one"]);
}

#[test]
fn restore_lost_answer() {
    // It arrived.
    let mut it = three();
    it.restore(1);
    it.it
        .wiki
        .trouble_at("POST /wiki/rest/api/content/", Trouble::LoseAfter);
    it.send();
    assert_eq!(it.versions(), 4);
    it.finish();
    it.assert_done();
    assert_eq!((it.versions(), it.asked_to_restore()), (4, 1));

    // It arrived, and Kim went on. It isn't sent again, whatever is there now.
    let mut it = three();
    it.restore(1);
    it.it
        .wiki
        .trouble_at("POST /wiki/rest/api/content/", Trouble::LoseAfter);
    it.send();
    it.kim.publish(it.id, doc(&["one, kim"]));
    it.finish();
    it.assert_done();
    assert_eq!(
        (it.site(), it.asked_to_restore()),
        (vec!["one, kim".into()], 1)
    );

    // It never came, and Kim published meanwhile.
    let mut it = three();
    it.restore(1);
    it.it
        .wiki
        .trouble_at("POST /wiki/rest/api/content/", Trouble::LoseBefore);
    it.send();
    it.kim.publish(it.id, doc(&["kim"]));
    it.finish();
    assert_eq!(it.states(), [WikiState::Refused(Why::NewerVersion)]);
    assert_eq!(it.site(), ["kim"]);

    // It never came, and nothing happened.
    let mut it = three();
    it.restore(1);
    it.it
        .wiki
        .trouble_at("POST /wiki/rest/api/content/", Trouble::LoseBefore);
    it.send();
    it.finish();
    it.assert_done();
    assert_eq!((it.site(), it.versions()), (vec!["one".into()], 4));
}

#[test]
fn restore_after_the_numbers_moved() {
    let mut it = three();
    it.restore(2);
    let line = format!("DELETE /wiki/rest/api/content/{}/version/1", it.id);
    assert_eq!(it.kim.send(&line, Value::Null).0, 204);
    it.finish();
    it.assert_done();
    assert_eq!(it.site(), ["two"]);

    let mut it = three();
    it.restore(1);
    let line = format!("DELETE /wiki/rest/api/content/{}/version/1", it.id);
    it.kim.send(&line, Value::Null);
    it.send();
    assert_eq!(it.states(), [WikiState::Refused(Why::VersionGone)]);
}

/// Confluence would make a second page with that title.
#[test]
fn restore_a_title_that_is_taken() {
    let mut it = page(&["one"]);
    let line = format!("PUT /wiki/api/v2/pages/{}/title", it.id);
    it.it
        .wiki
        .send(&line, json!({"status": "current", "title": "Other"}));
    let other = it.it.wiki.page(it.it.space, "Plan", doc(&["x"]));
    it.it.only(Part::Changes);
    it.restore(1);
    it.send();
    let why = Why::TitleTaken(Some(other));
    assert_eq!(it.states(), [WikiState::Refused(why)]);
    assert_eq!(it.title(), "Other");
}

/// What this person wrote and didn't publish stays, on the restored text.
#[test]
fn restore_below_a_draft() {
    let mut it = page(&["one", "b"]);
    it.kim.publish(it.id, doc(&["two", "b"]));
    it.it.only(Part::Changes);
    it.write(&["two", "b", "mine"]);
    it.restore(1);
    it.finish();
    assert_eq!(it.site(), ["one", "b"]);
    assert_eq!(it.draft_words().unwrap(), ["one", "b", "mine"]);
}

#[test]
fn delete() {
    let mut it = three();
    // Both by the numbers that they have now.
    it.delete_version(1);
    it.delete_version(2);
    it.finish();
    it.assert_done();
    assert_eq!(it.texts(), ["three"]);
    // The numbers went down, and publishing goes on from there.
    it.put(&["four"]);
    it.finish();
    it.assert_done();
    assert_eq!(it.texts(), ["three", "four"]);

    let (id, now, newest) = (it.id, it.now(), it.version_of(2));
    let seen = newest.version.at;
    let done = it.store().delete_version(id, &newest, seen, now).unwrap();
    assert_eq!(done, Err(NotNow::CurrentVersion));
}

#[test]
fn delete_version_lost_answer() {
    let mut it = three();
    it.delete_version(1);
    it.it
        .wiki
        .trouble_at("DELETE /wiki/rest/api/content/", Trouble::LoseAfter);
    it.send();
    it.finish();
    it.assert_done();
    assert_eq!(it.texts(), ["two", "three"], "the next one stays");
}

#[test]
fn delete_version_after_renumbering() {
    let mut it = three();
    it.delete_version(2);
    let line = format!("DELETE /wiki/rest/api/content/{}/version/1", it.id);
    it.kim.send(&line, Value::Null);
    it.finish();
    it.assert_done();
    assert_eq!(it.texts(), ["three"]);
    assert_eq!(it.version_of(1).by.as_deref(), Some(OTHER_ID));
}
