use chrono::TimeDelta;

use super::*;
use crate::{
    fake_wiki::{Trouble, doc},
    wiki::{
        PageStatus,
        edits::{
            Why,
            tests::{Page, page},
        },
        sync::Part,
    },
};

/// The page of [`page`] and three more.
fn four() -> (Page, Vec<u64>) {
    let mut p = page(&["a"]);
    let more = ["B", "C", "D"].map(|it| p.it.wiki.page(p.it.space, it, doc(&["x"])));
    p.it.only(Part::Changes);
    p.it.only(Part::Extras);
    p.it.wiki.forget_requests();
    let all = [vec![p.id], more.to_vec()].concat();
    (p, all)
}

impl Page {
    fn label_all(&mut self, ids: &[u64], name: &str) -> crate::wiki::Undo {
        let now = self.now();
        self.store().start_batch("label", ids.len(), now).unwrap();
        let done = self.store().set_labels_of(ids, &[name], &[], now);
        done.unwrap().unwrap()
    }

    /// How often a label of this one went out.
    fn posts(&self, id: u64) -> usize {
        let all = self.it.asked(&format!("/{id}/label"));
        all.iter().filter(|it| it.starts_with("POST")).count()
    }

    fn labels_on(&self, id: u64) -> Vec<String> {
        let line = format!("GET /wiki/api/v2/pages/{id}/labels");
        let all = self.it.wiki.send(&line, serde_json::Value::Null).1;
        let all = all["results"].as_array().unwrap().iter();
        // A star is a label too, of someone's own.
        let all = all.filter(|it| it["prefix"] == "global");
        all.map(|it| it["name"].as_str().unwrap().into()).collect()
    }

    fn one_batch(&mut self) -> Batch {
        let mut all = self.store().batches().unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }
}

#[test]
fn refusal_in_the_middle() {
    let (mut p, ids) = four();
    let line = format!("/{}/label", ids[1]);
    p.it.wiki.trouble_at(&line, Trouble::Refuse(400, "no"));
    let _ = p.label_all(&ids, "vat");
    let batch = p.one_batch();
    assert_eq!((batch.count, batch.left, batch.stopped), (4, 4, 0));
    p.finish();
    let batch = p.one_batch();
    assert_eq!((batch.count, batch.left, batch.stopped), (4, 0, 1));
    let there: Vec<bool> = ids.iter().map(|id| !p.labels_on(*id).is_empty()).collect();
    assert_eq!(there, [true, false, true, true]);
    // The refusal is about its page.
    let edits = p.store().edits().unwrap();
    assert_eq!((edits.len(), edits[0].content), (1, ids[1]));
    p.store().drop_edit(edits[0].id).unwrap().unwrap();
    assert_eq!(p.store().batches().unwrap(), []);
}

#[test]
fn restart_in_the_middle() {
    let (mut p, ids) = four();
    let _ = p.label_all(&ids, "vat");
    p.send();
    let batch = p.one_batch();
    let sent: usize = ids.iter().map(|id| p.posts(*id)).sum();
    assert!(sent > 0 && sent < 4, "{sent}");
    assert_eq!((batch.count, batch.left), (4, 4 - sent));
    p.it.restart();
    assert_eq!(p.one_batch(), batch);
    p.finish();
    assert_eq!(p.states(), []);
    for id in ids {
        assert_eq!((p.posts(id), p.labels_on(id)), (1, vec!["vat".to_string()]));
    }
}

/// Half a second between two of a batch. Something else doesn't wait for that.
#[test]
fn two_per_second() {
    let (mut p, ids) = four();
    let _ = p.label_all(&ids[..2], "vat");
    p.wait(1);
    let now = p.now();
    let _ = p.store().star(ids[3], true, now).unwrap().unwrap();
    let store = p.store();
    let first = store.next_edit(now, &[]).unwrap().0.unwrap();
    assert_eq!(first.content, ids[0]);
    store.pace(&first, now).unwrap();
    store.drop_edit(first.id).unwrap().unwrap();
    let other = store.next_edit(now, &[]).unwrap().0.unwrap();
    assert_eq!(other.content, ids[3]);
    // That one doesn't count for the pace.
    store.pace(&other, now + TimeDelta::seconds(9)).unwrap();
    store.drop_edit(other.id).unwrap().unwrap();
    let from = now + PACE;
    let early = store.next_edit(from - TimeDelta::milliseconds(1), &[]);
    let (none, soonest) = early.unwrap();
    assert!(none.is_none());
    assert_eq!(soonest, Some(from));
    let second = store.next_edit(from, &[]).unwrap().0.unwrap();
    assert_eq!(second.content, ids[1]);
    // The clock goes back an hour.
    store.pace(&second, from).unwrap();
    let back = now - TimeDelta::hours(1);
    store.pace(&second, back).unwrap();
    assert!(store.next_edit(back + PACE, &[]).unwrap().0.is_some());
}

/// Undo takes the label only from where this batch put it.
#[test]
fn undo_labels() {
    let (mut p, ids) = four();
    p.kim.label(ids[2], "vat");
    p.it.only(Part::Extras);
    p.it.wiki.forget_requests();
    let undo = p.label_all(&ids, "vat");
    p.finish();
    assert_eq!(p.posts(ids[2]), 0);
    let now = p.now();
    p.store().start_batch("label", 3, now).unwrap();
    let _ = p.store().undo(&undo, now).unwrap().unwrap();
    assert_eq!(p.one_batch().left, 3);
    p.finish();
    let there: Vec<bool> = ids.iter().map(|id| !p.labels_on(*id).is_empty()).collect();
    assert_eq!(there, [false, false, true, false]);
}

#[test]
fn stopping_the_rest() {
    let (mut p, ids) = four();
    let _ = p.label_all(&ids, "vat");
    let now = p.now();
    let _ = p.store().star(ids[3], true, now).unwrap().unwrap();
    p.send();
    let batch = p.one_batch();
    assert_eq!(p.store().stop_batch(batch.made).unwrap(), batch.left);
    assert_eq!(p.store().batches().unwrap(), []);
    p.finish();
    let there = ids
        .iter()
        .filter(|id| !p.labels_on(**id).is_empty())
        .count();
    assert_eq!(there, 4 - batch.left);
    // What someone did next to it went.
    let last = p.store().content(ids[3]).unwrap().unwrap();
    assert!(last.extras.unwrap().starred);
}

fn status(name: &str) -> PageStatus {
    PageStatus {
        name: name.into(),
        colour: "#36B37E".into(),
    }
}

/// What someone changed before the batch waits again, also when Confluence had refused that.
#[test]
fn stopping_gives_back_what_waited() {
    let (mut p, ids) = four();
    let before = p.now();
    for id in &ids[..2] {
        let done = p.store().set_status(*id, Some(&status("Draft")), before);
        let _ = done.unwrap().unwrap();
    }
    let refused = WikiState::Refused(Why::NotAllowed);
    p.store().stand_in_answer(ids[1], &refused, None).unwrap();
    let was = p.store().edits().unwrap();
    // Twice, so that the second batch takes the place of the first.
    for name in ["Done", "Checked"] {
        p.wait(1);
        let now = p.now();
        p.store().start_batch("status", 3, now).unwrap();
        let done = p.store();
        let done = done.set_status_of(&ids[..3], Some(&status(name)), now);
        let _ = done.unwrap().unwrap();
    }
    let made = p.one_batch().made;
    // Another batch doesn't forget the first one, which only the second one still knows.
    p.wait(1);
    let now = p.now();
    p.store().start_batch("label", 2, now).unwrap();
    assert_eq!(p.store().stop_batch(made).unwrap(), 3);
    assert_eq!(p.one_batch().left, 3);
    let first = p.store().edits().unwrap();
    assert!(first.iter().all(|it| it.data["to"]["name"] == "Done"));
    assert_eq!(p.store().stop_batch(first[0].made).unwrap(), 3);
    let now = p.store().edits().unwrap();
    let parts = |all: &[WikiEdit]| -> Vec<_> {
        let part = |it: &WikiEdit| (it.content, it.data.clone(), it.made, it.state.clone());
        all.iter().map(part).collect()
    };
    assert_eq!(parts(&now), parts(&was));
    p.finish();
    let there = p.store().content(ids[0]).unwrap().unwrap().extras.unwrap();
    assert_eq!(there.status, Some(status("Draft")));
}

/// Jirst doesn't know the labels of one page yet. "Undo" keeps its change from going out, and says
/// how many it can't take back when it went already.
#[test]
fn undo_where_nothing_is_known() {
    for goes_first in [false, true] {
        let (mut p, ids) = four();
        let new = p.it.wiki.page(p.it.space, "New", doc(&["x"]));
        p.it.only(Part::Changes);
        let known = p.store().content(new).unwrap().unwrap();
        assert!(known.extras.is_none());
        let both = [ids[0], new];
        let undo = p.label_all(&both, "vat");
        assert_eq!(undo.contents().len(), 2);
        if goes_first {
            p.finish();
        }
        p.wait(1);
        let now = p.now();
        p.store().start_batch("undo", 2, now).unwrap();
        let back = p.store().undo(&undo, now).unwrap().unwrap();
        assert_eq!(back.stays(), usize::from(goes_first));
        p.finish();
        assert_eq!(p.labels_on(ids[0]), [""; 0]);
        assert_eq!(p.labels_on(new).is_empty(), !goes_first);
    }
}

/// The batch only cancels what waited, so nothing goes out for that page. "Stop" brings it back.
#[test]
fn stopping_gives_back_what_a_batch_cancelled() {
    for stops in [true, false] {
        let (mut p, ids) = four();
        let now = p.now();
        let _ = p.store().star(ids[1], true, now).unwrap().unwrap();
        p.finish();
        let now = p.now();
        let _ = p.store().star(ids[0], true, now).unwrap().unwrap();
        let was = p.store().edits().unwrap();
        p.wait(1);
        let now = p.now();
        p.store().start_batch("star", 2, now).unwrap();
        let undo = p.store().star_all(&ids[..2], false, now).unwrap().unwrap();
        assert_eq!(undo.contents().len(), 2);
        assert_eq!(p.one_batch().left, 2);
        if stops {
            let made = p.one_batch().made;
            assert_eq!(p.store().stop_batch(made).unwrap(), 2);
            let now = p.store().edits().unwrap();
            assert_eq!((now.len(), &now[0].data), (1, &was[0].data));
        } else {
            p.it.wiki.forget_requests();
        }
        p.finish();
        assert_eq!(p.states(), []);
        let starred = |id: &u64| p.it.store().content(*id).unwrap().unwrap().extras.unwrap();
        let starred: Vec<bool> = ids[..2].iter().map(|id| starred(id).starred).collect();
        assert_eq!(starred, [stops, stops]);
        if !stops {
            let writes = p.it.asked(&format!("/{}/", ids[0]));
            assert!(writes.iter().all(|it| it.starts_with("GET")), "{writes:?}");
        }
    }
}

/// "Undo" of a batch that waits is done at once, also offline.
#[test]
fn undo_of_what_waits_leaves_nothing() {
    let (mut p, ids) = four();
    let undo = p.label_all(&ids, "vat");
    p.wait(1);
    let now = p.now();
    p.store().start_batch("undo", 4, now).unwrap();
    let _ = p.store().undo(&undo, now).unwrap().unwrap();
    assert_eq!(p.states(), []);
    assert_eq!(p.store().batches().unwrap(), []);
}

/// Taking back one of a batch in the list of what waits.
#[test]
fn dropping_one_gives_back_what_waited() {
    let (mut p, ids) = four();
    let now = p.now();
    let done = p.store().set_status(ids[0], Some(&status("Draft")), now);
    let _ = done.unwrap().unwrap();
    p.wait(1);
    let now = p.now();
    p.store().start_batch("status", 2, now).unwrap();
    let done = p.store();
    let done = done.set_status_of(&ids[..2], Some(&status("Done")), now);
    let _ = done.unwrap().unwrap();
    for left in [["Draft", "Done"].as_slice(), &["Done"]] {
        let all = p.store().edits().unwrap();
        let edit = all.iter().find(|it| it.content == ids[0]).unwrap().id;
        p.store().drop_edit(edit).unwrap().unwrap();
        let all = p.store().edits().unwrap();
        let mut names: Vec<_> = all.iter().map(|it| it.data["to"]["name"].clone()).collect();
        names.sort_by_key(|it| *it != "Draft");
        assert_eq!(names, left);
    }
}
