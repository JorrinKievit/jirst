use serde_json::json;

use super::{tests::page, *};
use crate::{
    edits::is_new,
    fake_wiki::{ACCOUNT_ID, FakeWiki, Plan, Trouble, doc},
    wiki::{
        Life, WikiEvent,
        sync::{
            Part,
            tests::{Setup, setup},
        },
    },
};

/// Two spaces, and nothing in them yet but their home pages.
struct Site {
    it: Setup,
    kim: FakeWiki,
    space: u64,
    other: u64,
}

fn paid() -> Site {
    let it = setup();
    it.wiki.plan(Plan::Paid);
    let other = it.wiki.space("CD", "Other");
    Site {
        kim: it.wiki.other_person(),
        space: it.space,
        other,
        it,
    }
}

const OPEN: Agreed = Agreed::NotAsked;

impl Site {
    fn page(&self, under: u64, title: &str) -> u64 {
        self.it.wiki.page(under, title, doc(&["x"]))
    }

    /// Everything on the site is in the copy.
    fn ready(&mut self) {
        self.it.settle();
        self.it.only(Part::Extras);
        self.it.wiki.forget_requests();
    }

    fn store(&mut self) -> &mut Store {
        &mut self.it.syncer.store
    }

    fn now(&self) -> DateTime<Utc> {
        self.it.syncer.now()
    }

    fn home(&self, space: u64) -> u64 {
        self.it.store().space(space).unwrap().unwrap().home.unwrap()
    }

    fn below(&self, parent: u64) -> Target {
        let space = self.it.store().content(parent).unwrap().unwrap().space;
        Target {
            space,
            parent: Some(parent),
            before: None,
        }
    }

    fn move_to(&mut self, ids: &[u64], to: &Target, agreed: &Agreed) -> Vec<i64> {
        let now = self.now();
        self.store().move_to(ids, to, agreed, now).unwrap().unwrap()
    }

    fn trash(&mut self, ids: &[u64], agreed: &Agreed) {
        let now = self.now();
        self.store().trash(ids, agreed, now).unwrap().unwrap();
    }

    fn restore(&mut self, id: u64, agreed: &Agreed) -> Option<i64> {
        let now = self.now();
        self.store().restore(id, agreed, now).unwrap().unwrap()
    }

    fn copy(&mut self, id: u64, to: &Target, with: &CopyWith, agreed: &Agreed) {
        let now = self.now();
        self.store()
            .copy(id, to, with, agreed, now)
            .unwrap()
            .unwrap();
        // Two copies are never made at the same moment.
        self.it.syncer.ahead += chrono::TimeDelta::milliseconds(1);
    }

    fn send(&mut self) {
        self.it.syncer.send_edits().unwrap();
    }

    /// Sends until nothing waits for a time any more.
    fn finish(&mut self) {
        for _ in 0..8 {
            self.send();
            self.it.syncer.ahead += chrono::TimeDelta::minutes(3);
        }
    }

    fn states(&mut self) -> Vec<WikiState> {
        let all = self.store().edits().unwrap();
        all.into_iter().map(|it| it.state).collect()
    }

    /// The titles in the copy, each with a dot for how deep it is.
    fn tree(&self, space: u64) -> Vec<String> {
        let tree = self.it.store().tree(space).unwrap();
        assert!(tree.other.is_empty(), "{:?}", tree.other);
        let line = |it: crate::wiki::Node| ".".repeat(it.level) + &it.title;
        tree.rows.into_iter().map(line).collect()
    }

    /// The same on the site.
    fn on_site(&self, space: u64) -> Vec<String> {
        let mut out = Vec::new();
        let mut next = vec![("page".to_string(), self.home(space), 0)];
        while let Some((kind, id, level)) = next.pop() {
            let get = |rest: &str| {
                let line = format!("GET /wiki/api/v2/{kind}s/{id}{rest}");
                self.it.wiki.send(&line, Value::Null).1
            };
            let title = get("")["title"].as_str().unwrap().to_string();
            out.push(".".repeat(level) + &title);
            let below = get("/direct-children?limit=250");
            for it in below["results"].as_array().unwrap().iter().rev() {
                let id = it["id"].as_str().unwrap().parse().unwrap();
                next.push((it["type"].as_str().unwrap().into(), id, level + 1));
            }
        }
        out
    }

    /// Nothing waits, and the copy has what the site has.
    fn assert_same(&mut self, space: u64, wanted: &[&str]) {
        assert_eq!(self.states(), []);
        assert_eq!(self.on_site(space), wanted);
        assert_eq!(self.tree(space), wanted);
    }

    /// Only the account of these tests, and this group, can see it.
    fn only_group(&self, id: u64, group: &str) {
        let principals = json!([{"principalType": "user", "principalId": ACCOUNT_ID}]);
        let read = json!([{"principalType": "group", "principalId": group}]);
        let body = json!({"permissions": [{"operation": "update", "principals": principals},
            {"operation": "read", "principals": read}]});
        let line = format!("PUT /wiki/api/v2/pages/{id}/permissions");
        assert_eq!(self.it.wiki.send(&line, body).0, 200);
        self.it.wiki.restrict(id, "VIEW_RESTRICTED");
    }

    fn kim_sees(&self, id: u64) -> bool {
        let line = format!("GET /wiki/api/v2/pages/{id}");
        self.kim.send(&line, Value::Null).0 == 200
    }

    fn asks(&mut self) -> Vec<u64> {
        let edit = self.store().edits().unwrap().remove(0);
        assert_eq!(edit.state, WikiState::Asks);
        edit.asks().iter().map(|it| it.content).collect()
    }

    fn answer(&mut self, agreed: impl Fn(Vec<Audience>) -> Agreed) {
        let edit = self.store().edits().unwrap().remove(0);
        let agreed = agreed(edit.asks());
        self.store().answer_audience(edit.id, &agreed).unwrap();
    }

    fn audience(&mut self, change: &TreeChange) -> Vec<Audience> {
        let ask = self.it.syncer.way.site.clone();
        let now = self.now();
        let weighing = self.store().weigh(change, now).unwrap();
        weighing.audience(&ask).unwrap()
    }

    /// Requests that change something.
    fn writes(&self) -> Vec<String> {
        let all = self.it.wiki.requests().into_iter();
        all.filter(|it| !it.starts_with("GET")).collect()
    }
}

/// Before, at the end, in another order and into a folder. It shows at once, and the site and the
/// copy have the same afterwards.
#[test]
fn moving_in_a_space() {
    let mut s = paid();
    let [a, b, c] = ["A", "B", "C"].map(|it| s.page(s.space, it));
    let a1 = s.page(a, "A1");
    let folder = s.it.wiki.folder(s.space, "Folder");
    s.ready();
    let first = Target {
        before: Some(a),
        ..s.below(s.home(s.space))
    };
    // In the order of the tree, whatever the order in which someone chose them.
    s.move_to(&[c, b], &first, &OPEN);
    s.move_to(&[a1], &s.below(folder), &OPEN);
    let wanted = ["Team Home", ".B", ".C", ".A", ".Folder", "..A1"];
    assert_eq!(s.tree(s.space), wanted);
    s.send();
    s.assert_same(s.space, &wanted);
    // Undo is a move to where it was.
    s.move_to(&[a1], &s.below(a), &OPEN);
    let place = s.store().place_of(b).unwrap().unwrap();
    assert_eq!(place.before, Some(c));
    s.move_to(&[b], &s.below(a), &OPEN);
    // Back before it went out: there is nothing left to send.
    assert_eq!(s.move_to(&[b], &place, &OPEN), [0; 0]);
    s.send();
    let wanted = ["Team Home", ".B", ".C", ".A", "..A1", ".Folder"];
    s.assert_same(s.space, &wanted);
}

#[test]
fn into_itself() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    let b = s.page(a, "B");
    let c = s.page(b, "C");
    s.ready();
    let now = s.now();
    for parent in [a, b, c] {
        let to = s.below(parent);
        let done = s.store().move_to(&[a], &to, &OPEN, now).unwrap();
        assert_eq!(done, Err(NotNow::IntoItself));
    }
    // Also when only a move that waits makes it so.
    let d = s.page(s.space, "D");
    s.it.only(Part::Changes);
    s.move_to(&[a], &s.below(d), &OPEN);
    let to = s.below(c);
    let done = s.store().move_to(&[d], &to, &OPEN, now).unwrap();
    assert_eq!(done, Err(NotNow::IntoItself));
    // What is below a chosen one goes along with it.
    let back = Target {
        before: Some(d),
        ..s.below(s.home(s.space))
    };
    assert_eq!(s.move_to(&[c, a], &back, &OPEN), [0; 0]);
    s.send();
    assert_eq!(s.writes(), [""; 0]);
}

/// A page and one below it: it moves once, and what is below it goes along. The rest of the batch
/// goes too.
#[test]
fn parent_and_child_selected() {
    let mut s = paid();
    let [a, b, c] = ["A", "B", "C"].map(|it| s.page(s.space, it));
    let a1 = s.page(a, "A1");
    s.ready();
    let now = s.now();
    s.store().start_batch("move", 3, now).unwrap();
    let to = s.below(c);
    let made = s.store().move_to(&[a, a1, b], &to, &OPEN, now).unwrap();
    assert_eq!(made.unwrap().len(), 2);
    s.finish();
    assert_eq!(s.writes().len(), 2, "{:?}", s.writes());
    s.assert_same(s.space, &["Team Home", ".C", "..A", "...A1", "..B"]);
    assert_eq!(s.store().batches().unwrap(), []);
}

/// Someone moved one of them before, and that didn't go yet.
#[test]
fn stopping_a_move_gives_back_the_one_before() {
    let mut s = paid();
    let [a, b, c, d] = ["A", "B", "C", "D"].map(|it| s.page(s.space, it));
    s.ready();
    s.move_to(&[a], &s.below(b), &OPEN);
    s.it.syncer.ahead += chrono::TimeDelta::minutes(1);
    let now = s.now();
    s.store().start_batch("move", 2, now).unwrap();
    let to = s.below(c);
    let made = s.store().move_to(&[a, d], &to, &OPEN, now).unwrap();
    assert_eq!(made.unwrap().len(), 2);
    assert_eq!(s.tree(s.space), ["Team Home", ".B", ".C", "..A", "..D"]);
    let made = s.store().batches().unwrap()[0].made;
    assert_eq!(s.store().stop_batch(made).unwrap(), 2);
    s.finish();
    s.assert_same(s.space, &["Team Home", ".B", "..A", ".C", ".D"]);
}

/// The batch brings it back to where Confluence has it, so there is nothing to send for it.
#[test]
fn stopping_a_move_that_cancelled_another() {
    let mut s = paid();
    let [a, b, _, d] = ["A", "B", "C", "D"].map(|it| s.page(s.space, it));
    s.ready();
    let place = s.store().places_of(&[a]).unwrap().remove(0).1;
    s.move_to(&[a], &s.below(b), &OPEN);
    s.it.syncer.ahead += chrono::TimeDelta::minutes(1);
    let now = s.now();
    s.store().start_batch("move", 2, now).unwrap();
    let done = s.store().move_to(&[a, d], &place, &OPEN, now).unwrap();
    assert_eq!(done.unwrap().len(), 2);
    assert_eq!(s.tree(s.space), ["Team Home", ".A", ".D", ".B", ".C"]);
    let made = s.store().batches().unwrap()[0].made;
    assert_eq!(s.store().stop_batch(made).unwrap(), 2);
    s.finish();
    s.assert_same(s.space, &["Team Home", ".B", "..A", ".C", ".D"]);
}

/// Nobody can see whether the first move arrived. It doesn't go again without "Try again".
#[test]
fn stopping_keeps_the_question_of_the_move_before() {
    let mut s = paid();
    let [a, b, c, d] = ["A", "B", "C", "D"].map(|it| s.page(s.space, it));
    s.ready();
    s.move_to(&[a], &s.below(b), &OPEN);
    let unsure = WikiState::Unsure;
    s.store().stand_in_answer(a, &unsure, None).unwrap();
    s.it.syncer.ahead += chrono::TimeDelta::minutes(1);
    let now = s.now();
    s.store().start_batch("move", 2, now).unwrap();
    let to = s.below(c);
    let done = s.store().move_to(&[a, d], &to, &OPEN, now).unwrap();
    assert_eq!(done.unwrap().len(), 2);
    let made = s.store().batches().unwrap()[0].made;
    s.store().stop_batch(made).unwrap();
    assert_eq!(s.states(), [unsure]);
}

/// Someone writes on it for those who see it below the restricted page. "Stop" brings it to an open
/// one, so those words don't go out.
#[test]
fn stopping_a_move_holds_words_for_fewer_people() {
    let mut s = paid();
    let [closed, open, d] = ["Closed", "Open", "D"].map(|it| s.page(s.space, it));
    let [a, inside] = ["A", "Inside"].map(|it| s.page(closed, it));
    let line = format!("PUT /wiki/api/v2/pages/{closed}/restriction-state");
    s.elsewhere(&line, json!({"state": "VIEW_RESTRICTED"}));
    s.ready();
    s.move_to(&[a], &s.below(open), &OPEN);
    s.it.syncer.ahead += chrono::TimeDelta::minutes(1);
    let now = s.now();
    s.store().start_batch("move", 2, now).unwrap();
    let to = s.below(inside);
    let done = s.store().move_to(&[a, d], &to, &OPEN, now).unwrap();
    assert_eq!(done.unwrap().len(), 2);
    let made = s.store().batches().unwrap()[0].made;
    let mut p = super::tests::Page::of(s.it, a);
    p.put(&["For fewer people"]);
    p.store().stop_batch(made).unwrap();
    let all = p.store().edits().unwrap();
    let steps: Vec<_> = all.iter().map(|it| (it.content, &*it.step)).collect();
    assert_eq!(steps, [(a, "move")]);
    assert_eq!(p.draft_words().unwrap(), ["For fewer people"]);
}

#[test]
fn both_move() {
    let mut s = paid();
    let [a, b] = ["A", "B"].map(|it| s.page(s.space, it));
    s.ready();
    s.move_to(&[a], &s.below(b), &OPEN);
    let line = format!("PUT /wiki/rest/api/content/{b}/move/append/{a}");
    assert_eq!(s.kim.send(&line, json!({})).0, 200);
    s.send();
    assert_eq!(s.states(), [WikiState::Refused(Why::IntoItself)]);
    s.it.only(Part::Compare);
    let wanted = ["Team Home", ".A", "..B"];
    assert_eq!(
        (s.on_site(s.space), s.tree(s.space)),
        (s.tree(s.space), wanted.map(String::from).into())
    );

    // The other one is only faster than the request.
    let edit = s.store().edits().unwrap()[0].id;
    s.store().drop_edit(edit).unwrap().unwrap();
    let c = s.page(s.space, "C");
    s.it.only(Part::Changes);
    s.move_to(&[c], &s.below(a), &OPEN);
    let line = format!("PUT /wiki/rest/api/content/{a}/move/append/{c}");
    s.it.wiki.before(1, "/move/", move |wiki| {
        wiki.send(&line, json!({}));
    });
    s.send();
    let states = s.states();
    let [WikiState::Refused(Why::Said(words))] = &states[..] else {
        panic!("{states:?}");
    };
    assert!(words.starts_with("Cannot move"), "{words}");
    s.it.only(Part::Compare);
    assert_eq!(s.tree(s.space), ["Team Home", ".C", "..A", "...B"]);
}

#[test]
fn to_another_space() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    let b = s.page(a, "B");
    let c = s.page(b, "C");
    s.ready();
    let to = s.below(s.home(s.other));
    // Always a question, because other people are there.
    s.move_to(&[a], &to, &OPEN);
    assert_eq!(s.tree(s.other), ["Other Home", ".A", "..B", "...C"]);
    assert_eq!(s.tree(s.space), ["Team Home"]);
    assert_eq!(s.store().place_of(c).unwrap().unwrap().space, s.other);
    s.send();
    assert_eq!((s.asks(), s.writes()), (vec![a], vec![]));
    // It didn't go, so it is where it was.
    assert_eq!(s.tree(s.space).len(), 4);
    s.answer(Agreed::Open);
    s.send();
    s.assert_same(s.other, &["Other Home", ".A", "..B", "...C"]);
    s.assert_same(s.space, &["Team Home"]);
}

#[test]
fn title_exists_there() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.page(a, "Plan");
    s.page(s.other, "Plan");
    s.ready();
    let to = s.below(s.home(s.other));
    let found = s.audience(&TreeChange::Move {
        ids: vec![a],
        to: to.clone(),
    });
    s.move_to(&[a], &to, &Agreed::Open(found));
    s.send();
    let states = s.states();
    let [WikiState::Refused(Why::Said(words))] = &states[..] else {
        panic!("{states:?}");
    };
    assert!(
        words.contains("Plan") && !words.contains("Exception"),
        "{words}"
    );
    assert_eq!(s.on_site(s.space), ["Team Home", ".A", "..Plan"]);
    assert_eq!(s.tree(s.space), s.on_site(s.space));
}

/// One that is refused is on the list, and the others go.
#[test]
fn one_refusal() {
    let mut s = paid();
    let [a, b, c, to] = ["A", "B", "C", "To"].map(|it| s.page(s.space, it));
    s.ready();
    let edits = s.move_to(&[a, b, c], &s.below(to), &OPEN);
    let line = format!("/content/{b}/move/");
    s.it.wiki.trouble_at(&line, Trouble::Refuse(403, "no"));
    s.send();
    let left = s.store().edits().unwrap();
    assert_eq!((left.len(), left[0].id, left[0].content), (1, edits[1], b));
    assert_eq!(left[0].state, WikiState::Refused(Why::NotAllowed));
    assert_eq!(s.tree(s.space), ["Team Home", ".B", ".To", "..A", "..C"]);
    assert_eq!(s.on_site(s.space), s.tree(s.space));
}

#[test]
fn undo_trash_with_children() {
    let whole = ["Team Home", ".A", ".B", "..B1", "..B2", "...Deep", ".C"];
    let mut s = paid();
    let [_, b, _] = ["A", "B", "C"].map(|it| s.page(s.space, it));
    s.page(b, "B1");
    let b2 = s.page(b, "B2");
    s.page(b2, "Deep");
    s.ready();
    s.trash(&[b], &OPEN);
    // The children go up at once.
    let up = ["Team Home", ".A", ".B1", ".B2", "..Deep", ".C"];
    assert_eq!(s.tree(s.space), up);
    // Taken back before it went.
    assert_eq!(s.restore(b, &OPEN), None);
    assert_eq!(
        (s.tree(s.space), s.states()),
        (whole.map(String::from).into(), vec![])
    );

    s.trash(&[b], &OPEN);
    s.send();
    assert_eq!((s.states(), s.tree(s.space)), (vec![], s.on_site(s.space)));
    s.restore(b, &OPEN).unwrap();
    assert_eq!(s.tree(s.space), whole);
    s.send();
    s.assert_same(s.space, &whole);
    assert!(s.store().was_at(b).unwrap().is_none());

    // Several at once, from the bottom to the top, and back. Someone moved one of the children.
    s.trash(&[b, b2], &OPEN);
    s.send();
    let deep = s.it.store().tree(s.space).unwrap().rows;
    let deep = deep.iter().find(|it| it.title == "Deep").unwrap().id;
    s.move_to(&[deep], &s.below(s.home(s.space)), &OPEN);
    s.move_to(&[deep], &s.below(deep_parent(&s, "A")), &OPEN);
    s.send();
    s.restore(b, &OPEN);
    s.send();
    s.restore(b2, &OPEN);
    s.send();
    s.assert_same(
        s.space,
        &["Team Home", ".A", "..Deep", ".B", "..B1", "..B2", ".C"],
    );
}

fn deep_parent(s: &Site, title: &str) -> u64 {
    let tree = s.it.store().tree(s.space).unwrap().rows;
    tree.iter().find(|it| it.title == title).unwrap().id
}

/// Confluence can't bring those back, so there is a new one with the same pages in it.
#[test]
fn undo_trash_of_a_folder() {
    for lost in [None, Some(Trouble::LoseAfter), Some(Trouble::LoseBefore)] {
        let mut s = paid();
        let folder = s.it.wiki.folder(s.space, "Folder");
        s.page(folder, "In it");
        s.page(s.space, "Z");
        s.ready();
        let whole = ["Team Home", ".Folder", "..In it", ".Z"];
        s.trash(&[folder], &OPEN);
        s.send();
        s.assert_same(s.space, &["Team Home", ".In it", ".Z"]);
        s.restore(folder, &OPEN);
        assert_eq!(s.tree(s.space), whole);
        if let Some(lost) = lost {
            s.it.wiki.trouble(lost);
            s.send();
            s.it.restart();
        }
        s.finish();
        s.assert_same(s.space, &whole);
    }
}

#[test]
fn restoring_under_a_taken_title() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.ready();
    s.trash(&[a], &OPEN);
    s.send();
    let new = s.page(s.space, "A");
    s.it.only(Part::Changes);
    s.restore(a, &OPEN);
    s.send();
    let taken = WikiState::Refused(Why::TitleTaken(Some(new)));
    assert_eq!(s.states(), [taken]);
    // A copy can have another title.
    let edit = s.store().edits().unwrap()[0].id;
    s.store().drop_edit(edit).unwrap().unwrap();
    let with = CopyWith {
        title: "A again".into(),
        ..CopyWith::default()
    };
    let found = s.audience(&TreeChange::Copy {
        id: a,
        to: s.below(s.home(s.space)),
        children: false,
        restrictions: false,
    });
    assert_eq!(found, []);
    s.copy(a, &s.below(s.home(s.space)), &with, &OPEN);
    s.send();
    s.assert_same(s.space, &["Team Home", ".A", ".A again"]);
}

/// What another computer put in the trash: nobody knows who could see it.
#[test]
fn restoring_what_someone_else_trashed() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.ready();
    s.kim
        .send(&format!("DELETE /wiki/api/v2/pages/{a}"), Value::Null);
    s.it.only(Part::Compare);
    let found = s.audience(&TreeChange::Restore(a));
    assert_eq!((found.len(), found[0].is_known()), (1, false));
    s.restore(a, &Agreed::Open(found));
    s.send();
    s.assert_same(s.space, &["Team Home", ".A"]);
}

#[test]
fn undo_trash_below_a_restricted_parent() {
    let mut s = paid();
    let top = s.page(s.space, "Top");
    let a = s.page(top, "A");
    let below = s.page(a, "Below");
    s.it.wiki.restrict(top, "VIEW_RESTRICTED");
    s.ready();
    s.trash(&[a], &OPEN);
    s.send();
    assert_eq!(
        s.states(),
        [],
        "what is below it is still below that parent"
    );
    s.restore(a, &OPEN);
    s.send();
    // It is below the home page for a moment.
    assert_eq!(s.asks(), [a]);
    assert!(!s.kim_sees(a));
    s.answer(Agreed::Open);
    // Jirst stops between the two requests, and something else waited before this one.
    s.it.wiki.trouble_at("/move/", Trouble::LoseBefore);
    s.send();
    assert!(s.kim_sees(a));
    let other = s.home(s.other);
    let now = s.now();
    s.store().rename(other, "Later", now).unwrap().unwrap();
    s.it.restart();
    s.it.wiki.forget_requests();
    s.it.syncer.ahead += chrono::TimeDelta::minutes(3);
    s.send();
    assert!(s.writes()[0].contains(&format!("/{a}/move/")));
    s.assert_same(s.space, &["Team Home", ".Top", "..A", "...Below"]);
    assert!(!s.kim_sees(a) && !s.kim_sees(below));

    // Kept restricted, nobody sees it in between.
    s.trash(&[a], &OPEN);
    s.send();
    s.restore(a, &OPEN);
    s.send();
    s.answer(Agreed::Keep);
    let kim = s.kim.clone();
    s.it.wiki.before(1, "/move/", move |_| {
        let line = format!("GET /wiki/api/v2/pages/{a}");
        assert_eq!(kim.send(&line, Value::Null).0, 404);
    });
    s.send();
    s.assert_same(s.space, &["Team Home", ".Top", "..A", "...Below"]);
}

/// A page without restrictions of its own below one that has them.
#[test]
fn restricted_parent() {
    for what in ["move", "trash", "archive", "copy", "copy tree", "restore"] {
        for keep in [false, true] {
            let mut s = paid();
            let top = s.page(s.space, "Top");
            let a = s.page(top, "A");
            s.page(a, "Below");
            let to = s.page(s.space, "To");
            s.it.wiki.restrict(top, "VIEW_RESTRICTED");
            s.ready();
            let place = s.below(to);
            let now = s.now();
            let change = match what {
                "move" => TreeChange::Move {
                    ids: vec![a],
                    to: place.clone(),
                },
                "trash" => TreeChange::Trash(vec![top]),
                "archive" => TreeChange::Archive(vec![top]),
                "restore" => TreeChange::Restore(a),
                _ => TreeChange::Copy {
                    id: a,
                    to: place.clone(),
                    children: what == "copy tree",
                    restrictions: true,
                },
            };
            if what == "restore" {
                s.trash(&[a], &OPEN);
                s.send();
            }
            // Asked before anything is in the queue, and again when nobody asked.
            let found = s.audience(&change);
            assert_eq!(found.len(), 1, "{what}");
            assert!(found[0].is_known() && found[0].can_be_kept());
            assert_eq!(found[0].content, a, "{what}");
            let with = CopyWith {
                children: what == "copy tree",
                title: "Copy ".into(),
                ..CopyWith::default()
            };
            match what {
                "move" => std::mem::drop(s.move_to(&[a], &place, &OPEN)),
                "trash" => s.trash(&[top], &OPEN),
                "archive" => {
                    s.store().archive(&[top], &OPEN, now).unwrap().unwrap();
                }
                "restore" => std::mem::drop(s.restore(a, &OPEN)),
                _ => s.copy(a, &place, &with, &OPEN),
            }
            s.it.wiki.forget_requests();
            s.send();
            assert_eq!((s.asks(), s.writes()), (vec![a], vec![]), "{what}");
            s.answer(if keep { Agreed::Keep } else { Agreed::Open });
            s.finish();
            assert_eq!(s.states(), [], "{what}");
            let tree = s.it.store().tree(s.space).unwrap().rows;
            let made = tree.iter().find(|it| it.title.starts_with("Copy"));
            let it = made.map_or(a, |it| it.id);
            assert_eq!(what.starts_with("copy"), made.is_some(), "{what}");
            // Back below its old parent it is as it was.
            let is_open = !keep && what != "restore";
            assert_eq!(s.kim_sees(it), is_open, "{what} {keep}");
            let writes = s.writes();
            let restricted = writes
                .iter()
                .position(|it| it.contains("restriction-state"));
            assert_eq!(restricted.is_some(), keep, "{what}: {writes:?}");
            if let Some(made) = made {
                assert_eq!(made.parent, Some(to), "{what}");
                assert_eq!(s.on_site(s.space), s.tree(s.space));
            }
        }
    }
}

/// A person who isn't in the list by name can be in a group, so a group is a restriction of its own.
#[test]
fn restricted_to_a_group() {
    let mut s = paid();
    let [top, same, less] = ["Top", "Same", "Less"].map(|it| s.page(s.space, it));
    let a = s.page(top, "A");
    s.only_group(top, "sales");
    s.only_group(same, "sales");
    s.it.wiki.restrict(less, "VIEW_RESTRICTED");
    s.ready();
    let moved = |s: &mut Site, to: u64| {
        let to = s.below(to);
        s.audience(&TreeChange::Move { ids: vec![a], to })
    };
    let home = s.home(s.space);
    assert_eq!(moved(&mut s, home).len(), 1);
    // The same people, or fewer.
    assert_eq!(moved(&mut s, same), []);
    assert_eq!(moved(&mut s, less), []);
    let found = moved(&mut s, home);
    let Only::These(who) = &found[0].before.only[0] else {
        panic!("{found:?}");
    };
    assert_eq!(who.groups, ["sales"]);

    // The copy gets the group too.
    s.move_to(&[a], &s.below(home), &Agreed::Keep(found));
    s.send();
    assert_eq!(s.states(), []);
    let line = format!("GET /wiki/api/v2/pages/{a}/permissions");
    let answer = s.it.wiki.send(&line, Value::Null).1.to_string();
    assert!(answer.contains("sales"), "{answer}");
}

/// What a page below it restricts itself is gone in a copy without restrictions.
#[test]
fn copy_of_a_restricted_page_below() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    let secret = s.page(a, "Secret");
    s.page(secret, "Deep");
    s.it.wiki.restrict(secret, "VIEW_RESTRICTED");
    s.ready();
    let copy = |s: &mut Site, restrictions| {
        let change = TreeChange::Copy {
            id: a,
            to: s.below(s.home(s.space)),
            children: true,
            restrictions,
        };
        let found = s.audience(&change);
        found.iter().map(|it| it.content).collect::<Vec<_>>()
    };
    assert_eq!(copy(&mut s, true), [0; 0]);
    assert_eq!(copy(&mut s, false), [secret]);
    // "Keep it restricted" takes them along.
    let with = CopyWith {
        children: true,
        title: "New ".into(),
        ..CopyWith::default()
    };
    s.copy(a, &s.below(s.home(s.space)), &with, &OPEN);
    s.send();
    s.answer(Agreed::Keep);
    s.finish();
    assert_eq!(s.states(), []);
    s.it.only(Part::Changes);
    let tree = s.it.store().tree(s.space).unwrap().rows;
    let made = tree.iter().find(|it| it.title == "New Secret").unwrap().id;
    assert!(!s.kim_sees(made));
}

/// It is made next to the first one, where Confluence gives it another title.
#[test]
fn restricted_copy_keeps_its_title() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.it.wiki.restrict(a, "VIEW_RESTRICTED");
    s.ready();
    let to = s.below(s.home(s.other));
    s.copy(a, &to, &CopyWith::default(), &OPEN);
    s.send();
    s.answer(Agreed::Keep);
    s.finish();
    assert_eq!(s.states(), []);
    s.it.only(Part::Changes);
    s.assert_same(s.other, &["Other Home", ".A"]);
    let made = s.it.store().tree(s.other).unwrap().rows;
    let made = made.iter().find(|it| it.title == "A").unwrap().id;
    assert!(!s.kim_sees(made));
}

/// The answer was about what there was then.
#[test]
fn restricted_while_waiting() {
    let mut s = paid();
    let top = s.page(s.space, "Top");
    let a = s.page(top, "A");
    s.ready();
    let home = s.home(s.space);
    let to = s.below(home);
    s.move_to(&[a], &to, &OPEN);
    s.it.wiki.restrict(top, "VIEW_RESTRICTED");
    s.send();
    assert_eq!((s.asks(), s.writes()), (vec![a], vec![]));
    s.answer(Agreed::Open);

    // Agreed to a list of some people, and now it's everyone.
    let edit = s.store().edits().unwrap()[0].id;
    s.store().drop_edit(edit).unwrap().unwrap();
    let small = s.page(s.space, "Small");
    s.only_group(small, "sales");
    s.it.only(Part::Changes);
    let to = s.below(small);
    let change = TreeChange::Move {
        ids: vec![a],
        to: to.clone(),
    };
    let found = s.audience(&change);
    assert_eq!(found.len(), 1);
    s.move_to(&[a], &to, &Agreed::Open(found));
    s.it.wiki.restrict(small, "OPEN");
    s.it.wiki.forget_requests();
    s.send();
    assert_eq!((s.asks(), s.writes()), (vec![a], vec![]));
    assert!(!s.kim_sees(a));
}

#[test]
fn restricting_refused() {
    for what in ["move", "copy"] {
        let mut s = paid();
        let top = s.page(s.space, "Top");
        let a = s.page(top, "A");
        s.it.wiki.restrict(top, "VIEW_RESTRICTED");
        s.ready();
        let to = s.below(s.home(s.space));
        match what {
            "move" => std::mem::drop(s.move_to(&[a], &to, &OPEN)),
            _ => s.copy(a, &to, &CopyWith::default(), &OPEN),
        }
        s.send();
        s.answer(Agreed::Keep);
        s.it.wiki.plan(Plan::Free);
        s.send();
        assert_eq!(
            s.states(),
            [WikiState::Refused(Why::CantRestrict)],
            "{what}"
        );
        assert_eq!(s.on_site(s.space), ["Team Home", ".Top", "..A"]);
        assert!(!s.kim_sees(a));
    }
}

/// Something above it that can't be read.
#[test]
fn unknown_restriction() {
    let mut s = paid();
    let top = s.page(s.space, "Top");
    let a = s.page(top, "A");
    s.ready();
    let to = s.below(s.home(s.space));
    let line = format!("GET /wiki/api/v2/pages/{top}/restriction-state");
    s.it.wiki.trouble_at(&line, Trouble::Refuse(404, "no"));
    s.move_to(&[a], &to, &OPEN);
    s.send();
    let edit = s.store().edits().unwrap().remove(0);
    let asks = edit.asks();
    assert_eq!((asks.len(), asks[0].is_known()), (1, false));
    assert_eq!(edit.state, WikiState::Asks);
}

/// Each step whose answer gets lost, before or after Confluence did it. Nothing is there twice.
#[test]
fn lost_answer_per_step() {
    let steps = [
        "folder",
        "link",
        "copy",
        "copy tree",
        "archive",
        "move",
        "trash",
    ];
    for what in steps {
        for lost in [Trouble::LoseAfter, Trouble::LoseBefore] {
            let mut s = paid();
            let a = s.page(s.space, "A");
            s.page(a, "B");
            s.ready();
            let (home, now) = (s.home(s.space), s.now());
            let to = s.below(home);
            let with = CopyWith {
                children: what == "copy tree",
                title: "C ".into(),
                ..CopyWith::default()
            };
            let space = s.space;
            match what {
                "folder" => std::mem::drop(s.store().make_folder(space, None, "F", now).unwrap()),
                "link" => {
                    let url = "https://example.com/a";
                    // One that is the same was there already.
                    let made = s.store().make_link(space, None, "L", url, now).unwrap();
                    made.unwrap();
                    s.send();
                    s.store()
                        .make_link(space, None, "L", url, now)
                        .unwrap()
                        .unwrap();
                }
                "archive" => std::mem::drop(s.store().archive(&[a], &OPEN, now).unwrap()),
                "move" => {
                    let first = Target {
                        before: Some(a),
                        ..to
                    };
                    let b = deep_parent(&s, "B");
                    s.move_to(&[b], &first, &OPEN);
                }
                "trash" => s.trash(&[a], &OPEN),
                _ => s.copy(a, &to, &with, &OPEN),
            }
            s.it.wiki.trouble(lost);
            s.send();
            assert_eq!(s.states(), [WikiState::Sending], "{what}");
            s.it.restart();
            // Not before it can't arrive any more.
            let writes = s.writes().len();
            s.it.syncer.ahead += chrono::TimeDelta::seconds(10);
            s.send();
            assert_eq!(s.writes().len(), writes, "{what} {lost:?}");
            // It waits for the task that the lost request started.
            let is_task = ["copy tree", "archive"].contains(&what) && lost == Trouble::LoseAfter;
            let tasks = s.store().long_tasks().unwrap();
            assert_eq!(tasks.len(), usize::from(is_task), "{what} {lost:?}");
            s.finish();
            s.it.only(Part::Changes);
            s.it.only(Part::Compare);
            let wanted: &[&str] = match what {
                "folder" => &["Team Home", ".A", "..B", ".F"],
                "link" => &["Team Home", ".A", "..B", ".L", ".L"],
                "copy" => &["Team Home", ".A", "..B", ".C"],
                "copy tree" => &["Team Home", ".A", "..B", ".C A", "..C B"],
                "move" => &["Team Home", ".B", ".A"],
                _ => &["Team Home", ".B"],
            };
            s.assert_same(s.space, wanted);
        }
    }
}

/// The first request only takes longer than that.
#[test]
fn folder_that_arrives_late() {
    let mut s = paid();
    s.ready();
    let (space, now) = (s.space, s.now());
    let was = s
        .store()
        .make_folder(space, None, "F", now)
        .unwrap()
        .unwrap();
    s.it.wiki.trouble(Trouble::LoseBefore);
    s.send();
    s.it.wiki.before(1, "POST /wiki/api/v2/folders", |wiki| {
        assert_eq!(wiki.arrive_late().0, 200);
    });
    s.finish();
    s.assert_same(s.space, &["Team Home", ".F"]);
    assert!(!is_new(s.store().real_id(was).unwrap()));
}

/// The id of the task is stored, so a restart asks how it went.
#[test]
fn restart_during_a_task() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.page(a, "B");
    s.ready();
    let with = CopyWith {
        children: true,
        title: "C ".into(),
        ..CopyWith::default()
    };
    s.copy(a, &s.below(s.home(s.space)), &with, &OPEN);
    s.send();
    let all = s.store().long_tasks().unwrap();
    let edit = s.store().edits().unwrap()[0].id;
    let busy = LongTask {
        edit,
        content: a,
        what: Doing::Copying,
        done: 0,
        of: Some(2),
    };
    assert_eq!(all, [busy]);
    assert_eq!(s.store().drop_edit(edit).unwrap(), Err(NotNow::OnItsWay));
    s.it.restart();
    s.finish();
    assert_eq!(s.it.asked("pagehierarchy/copy").len(), 1);
    assert_eq!(s.store().long_tasks().unwrap(), []);
    s.it.only(Part::Changes);
    s.assert_same(s.space, &["Team Home", ".A", "..B", ".C A", "..C B"]);
}

#[test]
fn three_hundred_and_one() {
    let mut s = paid();
    let all: Vec<u64> = (0..301)
        .map(|n| s.page(s.space, &format!("P{n:03}")))
        .collect();
    let below = s.page(all[0], "Below");
    s.ready();
    let now = s.now();
    s.store().start_batch("archive", 301, now).unwrap();
    s.store().archive(&all, &OPEN, now).unwrap().unwrap();
    assert_eq!(s.tree(s.space), ["Team Home", ".Below"]);
    assert_eq!(s.store().batches().unwrap()[0].left, 301);
    s.send();
    let busy = s.store().long_tasks().unwrap();
    assert_eq!((busy[0].what, busy[0].of), (Doing::Archiving, Some(301)));
    s.it.restart();
    // The line of the batch counts what the first request did.
    let mut left = Vec::new();
    for _ in 0..60 {
        s.send();
        s.it.syncer.ahead += chrono::TimeDelta::seconds(5);
        left.extend(s.store().batches().unwrap().first().map(|it| it.left));
    }
    left.dedup();
    assert_eq!(left, [301, 1]);
    s.finish();
    assert_eq!(s.it.asked("/content/archive").len(), 2);
    s.assert_same(s.space, &["Team Home", ".Below"]);
    let tree = s.it.store().tree(s.space).unwrap();
    assert_eq!((tree.archived.len(), tree.rows[1].id), (301, below));
}

/// One page of many can't be archived. The others are, and the edit names it.
#[test]
fn one_that_stays() {
    let mut s = paid();
    let all: Vec<u64> = (0..9).map(|n| s.page(s.space, &format!("P{n}"))).collect();
    s.ready();
    let own = json!({"permissions": [{"operation": "update",
        "principals": [{"principalType": "user", "principalId": crate::fake_wiki::OTHER_ID}]}]});
    let line = format!("PUT /wiki/api/v2/pages/{}", all[4]);
    let send = |part: &str, body| {
        s.it.wiki
            .send(&format!("{line}/{part}?allow-self-lockout=true"), body)
    };
    assert_eq!(send("permissions", own).0, 200);
    assert_eq!(
        send("restriction-state", json!({"state": "EDIT_RESTRICTED"})).0,
        200
    );
    let now = s.now();
    s.store().archive(&all, &OPEN, now).unwrap().unwrap();
    s.finish();
    let edit = s.store().edits().unwrap().remove(0);
    assert_eq!(edit.state, WikiState::Refused(Why::NotAllowed));
    assert_eq!(edit.stayed(), [all[4]]);
    assert_eq!(s.on_site(s.space), ["Team Home", ".P4"]);
    assert_eq!(s.tree(s.space), ["Team Home", ".P4"]);

    // Where nobody can archive, it doesn't ask for every page.
    let mut s = paid();
    let all: Vec<u64> = (0..40).map(|n| s.page(s.space, &format!("P{n}"))).collect();
    s.ready();
    s.it.wiki.plan(Plan::Free);
    let now = s.now();
    s.store().archive(&all, &OPEN, now).unwrap().unwrap();
    s.finish();
    let mut stayed = s.store().edits().unwrap()[0].stayed();
    stayed.reverse();
    assert_eq!(stayed, all);
    assert!(s.writes().len() < 15, "{}", s.writes().len());
}

/// A folder that is only here, with a page moved into it and a folder in it.
#[test]
fn new_folder_with_things_in_it() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.ready();
    let (space, now) = (s.space, s.now());
    let folder = s
        .store()
        .make_folder(space, None, " F ", now)
        .unwrap()
        .unwrap();
    let inner = s.store().make_folder(space, Some(folder), "G", now);
    let inner = inner.unwrap().unwrap();
    let to = Target {
        space,
        parent: Some(inner),
        before: None,
    };
    s.move_to(&[a], &to, &OPEN);
    let wanted = ["Team Home", ".F", "..G", "...A"];
    assert_eq!(s.tree(s.space), wanted);
    s.finish();
    s.assert_same(s.space, &wanted);
    let made = s.store().real_id(folder).unwrap();
    let events = s.it.events();
    assert!(events.contains(&WikiEvent::Made {
        was: folder,
        id: made
    }));

    // A title that is taken, and taking it back.
    let again = s
        .store()
        .make_folder(space, None, "F", now)
        .unwrap()
        .unwrap();
    s.move_to(
        &[a],
        &Target {
            parent: Some(again),
            ..to
        },
        &OPEN,
    );
    s.send();
    assert_eq!(s.states()[0], WikiState::Refused(Why::FolderTaken));
    let edit = s.store().edits().unwrap()[0].id;
    s.store().drop_edit(edit).unwrap().unwrap();
    s.finish();
    assert_eq!(s.states(), [WikiState::Refused(Why::NoPlace)]);
    assert_eq!(s.tree(s.space), wanted);

    for (title, url, why) in [
        ("L", "ftp://example.com", NotNow::NotALink),
        ("L", "example.com", NotNow::NotALink),
        ("L", "javascript:alert(1)", NotNow::NotALink),
        (" ", "https://example.com", NotNow::NoTitle),
    ] {
        let made = s.store().make_link(space, None, title, url, now).unwrap();
        assert_eq!(made, Err(why));
    }
}

#[test]
fn gone_for_good() {
    let mut s = paid();
    let [a, b] = ["A", "B"].map(|it| s.page(s.space, it));
    let body = json!({"spaceId": s.space.to_string(), "status": "draft", "title": "Draft"});
    let (_, answer) = s.it.wiki.send("POST /wiki/api/v2/pages", body);
    let draft: u64 = answer["id"].as_str().unwrap().parse().unwrap();
    s.ready();
    s.trash(&[a], &OPEN);
    s.send();
    let now = s.now();
    let trash = s
        .it
        .syncer
        .ask(|client| crate::wiki::calls::tree::trash(client, crate::wiki::Kind::Page, s.it.space));
    assert_eq!(
        trash.unwrap().iter().map(|it| it.id).collect::<Vec<_>>(),
        [a]
    );
    // B isn't in the trash.
    s.store().delete_for_good(&[a, b], now).unwrap();
    s.it.wiki.trouble(Trouble::LoseAfter);
    s.finish();
    assert_eq!(s.states(), [WikiState::Refused(Why::NotInTrash)]);
    assert!(s.store().content(a).unwrap().is_none());
    assert_eq!(s.store().content(b).unwrap().unwrap().status, Life::Current);
    let edit = s.store().edits().unwrap()[0].id;
    s.store().drop_edit(edit).unwrap().unwrap();

    // It would wait for its page for ever.
    s.it.look_open(draft);
    let comment = s.store().add_comment(draft, &doc(&["Hello"]), None, now);
    comment.unwrap().unwrap();
    s.store()
        .delete_draft(draft, now)
        .unwrap()
        .unwrap()
        .unwrap();
    s.store().delete_draft(b, now).unwrap().unwrap().unwrap();
    s.finish();
    assert_eq!(s.states(), [WikiState::Refused(Why::NotADraft)]);
    let line = format!("GET /wiki/api/v2/pages/{draft}");
    assert_eq!(s.it.wiki.send(&line, Value::Null).0, 404);
}

/// It would wait behind that for ever, and look as if it is gone.
#[test]
fn trash_with_a_question_open() {
    let mut p = page(&["a"]);
    let (id, now) = (p.id, p.now());
    p.store().rename(id, "Better", now).unwrap().unwrap();
    p.it.wiki.trouble_at("/title", Trouble::Refuse(400, "no"));
    p.send();
    let done = p.store().trash(&[id], &OPEN, now).unwrap();
    assert_eq!(done, Err(NotNow::AnswerFirst));
}

impl Site {
    /// Someone does this, and it isn't a request of Jirst.
    fn elsewhere(&self, line: &str, body: Value) -> Value {
        let (status, answer) = self.it.wiki.send(line, body);
        assert!(status < 300, "{line}: {status} {answer}");
        answer
    }

    fn put_elsewhere(&self, id: u64, below: u64) {
        let line = format!("PUT /wiki/rest/api/content/{id}/move/append/{below}");
        self.elsewhere(&line, json!({}));
    }

    /// Sends for a while that is too short for anyone to forget something.
    fn soon(&mut self) {
        for _ in 0..4 {
            self.send();
            self.it.syncer.ahead += chrono::TimeDelta::seconds(10);
        }
    }
}

/// It was open when Jirst put it in the trash. Someone brought it back, put it below a restricted
/// page and threw it away again. Confluence shows nothing of that in the trash.
#[test]
fn undo_after_someone_else_trashed_it() {
    for is_seen in [true, false] {
        let mut s = paid();
        let [a, top] = ["A", "Top"].map(|it| s.page(s.space, it));
        s.it.wiki.restrict(top, "VIEW_RESTRICTED");
        s.ready();
        s.trash(&[a], &OPEN);
        s.send();
        let page = format!("/wiki/api/v2/pages/{a}");
        let body = json!({"id": a.to_string(), "status": "current", "title": "A",
            "version": {"number": 2},
            "body": {"representation": "atlas_doc_format", "value": doc(&["x"]).to_string()}});
        s.elsewhere(&format!("PUT {page}"), body);
        s.put_elsewhere(a, top);
        if is_seen {
            s.it.only(Part::Compare);
        }
        s.elsewhere(&format!("DELETE {page}"), Value::Null);
        if is_seen {
            s.it.only(Part::Compare);
        } else {
            s.it.syncer.ahead += chrono::TimeDelta::minutes(11);
        }
        let found = s.audience(&TreeChange::Restore(a));
        assert!(found.len() == 1 && !found[0].is_known(), "{is_seen}");
        s.it.wiki.forget_requests();
        s.restore(a, &OPEN);
        s.send();
        assert_eq!((s.asks(), s.writes()), (vec![a], vec![]), "{is_seen}");
    }

    // One that never went.
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.ready();
    s.trash(&[a], &OPEN);
    s.it.wiki.trouble_at("DELETE", Trouble::Refuse(400, "no"));
    s.send();
    let edit = s.store().edits().unwrap().pop().unwrap();
    assert_eq!(edit.state, WikiState::Refused(Why::Said("no".into())));
    assert!(s.store().was_at(a).unwrap().is_some());
    s.store().drop_edit(edit.id).unwrap().unwrap();
    assert!(s.store().was_at(a).unwrap().is_none());
}

/// The new folder has none of the restrictions of the old one.
#[test]
fn undo_trash_of_a_restricted_folder() {
    for keep in [true, false] {
        let mut s = paid();
        let folder = s.it.wiki.folder(s.space, "Folder");
        let inside = s.page(folder, "In it");
        let line = format!("PUT /wiki/api/v2/folders/{folder}/restriction-state");
        s.elsewhere(&line, json!({"state": "VIEW_RESTRICTED"}));
        s.ready();
        s.trash(&[folder], &OPEN);
        s.send();
        // Kept, so that the page is still for nobody else.
        s.answer(Agreed::Keep);
        s.send();
        assert_eq!(s.states(), []);
        s.it.wiki.forget_requests();
        let found = s.audience(&TreeChange::Restore(folder));
        assert_eq!(found.len(), 1);
        assert!(found[0].can_be_kept());
        s.restore(folder, &OPEN);
        s.send();
        assert_eq!((s.asks(), s.writes()), (vec![folder], vec![]));
        if keep {
            // Not where nobody can restrict anything.
            s.it.wiki.plan(Plan::Free);
            s.answer(Agreed::Keep);
            s.send();
            assert_eq!(s.states(), [WikiState::Refused(Why::CantRestrict)]);
            assert!(s.writes().iter().all(|it| !it.starts_with("POST")));
            s.it.wiki.plan(Plan::Paid);
            let edit = s.store().edits().unwrap()[0].id;
            s.store().retry(edit).unwrap();
        } else {
            s.answer(Agreed::Open);
        }
        s.soon();
        s.assert_same(s.space, &["Team Home", ".Folder", "..In it"]);
        let new = deep_parent(&s, "Folder");
        assert_ne!(new, folder);
        let line = format!("GET /wiki/api/v2/folders/{new}");
        assert_eq!(s.kim.send(&line, Value::Null).0 == 200, !keep);
        assert!(!s.kim_sees(inside));
    }
}

/// One in the other, both in the trash, and back in every order.
#[test]
fn undo_trash_of_one_in_another() {
    for (outer, inner) in [("page", "page"), ("folder", "page"), ("folder", "folder")] {
        for inner_first in [true, false] {
            for at_once in [true, false] {
                let mut s = paid();
                let make = |s: &Site, kind: &str, below: u64, title: &str| match kind {
                    "page" => s.page(below, title),
                    _ => s.it.wiki.folder(below, title),
                };
                let top = make(&s, outer, s.space, "Top");
                let below = make(&s, inner, top, "Inner");
                s.page(below, "Deep");
                s.page(s.space, "Z");
                s.ready();
                let whole = ["Team Home", ".Top", "..Inner", "...Deep", ".Z"];
                s.trash(&[top, below], &OPEN);
                s.send();
                s.assert_same(s.space, &["Team Home", ".Deep", ".Z"]);
                let order = match inner_first {
                    true => [below, top],
                    false => [top, below],
                };
                for id in order {
                    s.restore(id, &OPEN);
                    if !at_once {
                        s.soon();
                    }
                }
                let what = format!("{inner} in {outer}, {inner_first} {at_once}");
                if at_once {
                    assert_eq!(s.tree(s.space), whole, "{what}");
                }
                s.soon();
                assert_eq!(s.states(), [], "{what}");
                assert_eq!(s.on_site(s.space), whole, "{what}");
                s.assert_same(s.space, &whole);
            }
        }
    }
}

/// Confluence takes what is in the trash along to the other space, where other people are.
#[test]
fn undo_when_its_parent_went_elsewhere() {
    let mut s = paid();
    let parent = s.page(s.space, "Parent");
    let a = s.page(parent, "A");
    s.page(a, "Child");
    s.ready();
    s.trash(&[a], &OPEN);
    s.send();
    s.put_elsewhere(parent, s.home(s.other));
    s.restore(a, &OPEN);
    s.send();
    assert_eq!(s.asks(), [a]);
    s.answer(Agreed::Open);
    s.soon();
    assert_eq!(s.states(), []);
    let there = ["Other Home", ".Parent", "..A", "...Child"];
    assert_eq!(s.on_site(s.other), there);
    s.it.only(Part::Compare);
    s.assert_same(s.other, &there);
}

/// Someone moves it between the two requests. What was below it stays, because others see it there.
#[test]
fn undo_while_someone_moves_it() {
    let mut s = paid();
    let [parent, to] = ["Parent", "To"].map(|it| s.page(s.space, it));
    let a = s.page(parent, "A");
    s.page(a, "Child");
    s.ready();
    s.trash(&[a], &OPEN);
    s.send();
    s.restore(a, &OPEN);
    s.it.wiki.trouble_at("/move/", Trouble::LoseBefore);
    s.send();
    s.put_elsewhere(a, to);
    s.it.syncer.ahead += chrono::TimeDelta::minutes(3);
    s.soon();
    let wanted = ["Team Home", ".Parent", "..Child", ".To", "..A"];
    s.assert_same(s.space, &wanted);
}

/// The text that was on its way is a draft again when the page stays.
#[test]
fn draft_that_is_not_deleted() {
    for is_refused in [true, false] {
        let mut p = page(&["a"]);
        p.put(&["one"]);
        let (id, now) = (p.id, p.now());
        let edit = p.store().delete_draft(id, now).unwrap().unwrap().unwrap();
        if is_refused {
            // Someone published it.
            p.send();
            assert_eq!(p.states(), [WikiState::Refused(Why::NotADraft)]);
        }
        p.store().drop_edit(edit).unwrap().unwrap();
        assert_eq!(p.states(), []);
        assert_eq!(p.store().drafts().unwrap().len(), 1);
        assert_eq!(p.draft_words().unwrap(), ["one"]);
        p.put(&["two"]);
        p.finish();
        assert_eq!(p.site(), ["two"]);
        p.assert_done();
    }
}

/// It went before Jirst had a copy, so only the list of the trash has it.
#[test]
fn trash_that_is_not_in_the_copy() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.elsewhere(&format!("DELETE /wiki/api/v2/pages/{a}"), Value::Null);
    s.ready();
    let found = s.audience(&TreeChange::Restore(a));
    assert!(found.len() == 1 && !found[0].is_known());
    let to = s.below(s.home(s.space));
    let copy = TreeChange::Copy {
        id: a,
        to,
        children: false,
        restrictions: false,
    };
    let copied = s.audience(&copy);
    assert!(copied.len() == 1 && !copied[0].is_known());
    s.restore(a, &Agreed::Open(found));
    s.send();
    s.assert_same(s.space, &["Team Home", ".A"]);
}

/// Confluence doesn't know the folder yet, so what is above it says who sees it.
#[test]
fn into_a_folder_that_is_only_here() {
    let mut s = paid();
    let top = s.page(s.space, "Top");
    let a = s.page(top, "A");
    s.it.wiki.restrict(top, "VIEW_RESTRICTED");
    s.ready();
    let (space, now) = (s.space, s.now());
    for (parent, wanted) in [(None, vec![a]), (Some(top), vec![])] {
        let folder = s.store().make_folder(space, parent, "F", now);
        let to = Target {
            space,
            parent: Some(folder.unwrap().unwrap()),
            before: None,
        };
        let found = s.audience(&TreeChange::Move { ids: vec![a], to });
        let found: Vec<_> = found.iter().map(|it| it.content).collect();
        assert_eq!(found, wanted);
    }
}

/// It waits for the folder without asking again and again, and goes when there is one.
#[test]
fn into_a_folder_that_is_refused() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    let old = s.it.wiki.folder(s.space, "F");
    s.ready();
    let (space, now) = (s.space, s.now());
    let folder = s.store().make_folder(space, None, "F", now);
    let to = Target {
        space,
        parent: Some(folder.unwrap().unwrap()),
        before: None,
    };
    s.move_to(&[a], &to, &OPEN);
    s.send();
    assert_eq!(s.states()[0], WikiState::Refused(Why::FolderTaken));
    s.it.wiki.forget_requests();
    s.soon();
    assert_eq!(s.it.wiki.requests(), [""; 0]);
    s.elsewhere(&format!("DELETE /wiki/api/v2/folders/{old}"), Value::Null);
    let edit = s.store().edits().unwrap()[0].id;
    s.store().retry(edit).unwrap();
    s.send();
    s.it.only(Part::Compare);
    s.assert_same(s.space, &["Team Home", ".F", "..A"]);
}

/// Confluence forgot about the task, and the copy is nowhere.
#[test]
fn copy_that_nobody_finds() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.ready();
    let with = CopyWith {
        children: true,
        title: "C ".into(),
        ..CopyWith::default()
    };
    s.copy(a, &s.below(s.home(s.space)), &with, &OPEN);
    s.send();
    let made = s.elsewhere("GET /wiki/rest/api/longtask", Value::Null);
    let made = &made["results"][0]["additionalDetails"]["destinationId"];
    let made = made.as_str().unwrap().to_string();
    s.elsewhere(&format!("DELETE /wiki/api/v2/pages/{made}"), Value::Null);
    s.it.wiki.forget_long_tasks();
    s.soon();
    assert_eq!(s.states(), [WikiState::Unsure]);
    let edit = s.store().edits().unwrap()[0].id;
    s.store().retry(edit).unwrap();
    s.finish();
    s.assert_same(s.space, &["Team Home", ".A", ".C A"]);
}

/// The same person copies something in the browser while the answer of ours is lost.
#[test]
fn copy_task_of_the_browser() {
    let mut s = paid();
    let [a, b] = ["A", "B"].map(|it| s.page(s.space, it));
    s.ready();
    let home = s.home(s.space);
    let with = CopyWith {
        children: true,
        title: "C ".into(),
        ..CopyWith::default()
    };
    s.copy(a, &s.below(home), &with, &OPEN);
    s.it.wiki.trouble(Trouble::LoseBefore);
    s.send();
    let body = json!({"destinationPageId": home.to_string(), "copyDescendants": true,
        "titleOptions": {"prefix": "X "}});
    let line = format!("POST /wiki/rest/api/content/{b}/pagehierarchy/copy");
    s.elsewhere(&line, body);
    s.finish();
    s.it.only(Part::Compare);
    s.assert_same(s.space, &["Team Home", ".A", ".B", ".X B", ".C A"]);
}

/// Every order of three things.
const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

#[test]
fn undo_trash_of_three_in_each_other() {
    for is_folder in [[false; 3], [true, false, true]] {
        for order in ORDERS {
            for at_once in [true, false] {
                let mut s = paid();
                let mut all = Vec::new();
                for (title, is_folder) in ["A", "B", "C"].into_iter().zip(is_folder) {
                    let below = all.last().copied().unwrap_or(s.space);
                    all.push(match is_folder {
                        true => s.it.wiki.folder(below, title),
                        false => s.page(below, title),
                    });
                }
                s.page(all[2], "Deep");
                s.page(s.space, "Z");
                s.ready();
                s.trash(&all, &OPEN);
                s.send();
                s.assert_same(s.space, &["Team Home", ".Deep", ".Z"]);
                let whole = ["Team Home", ".A", "..B", "...C", "....Deep", ".Z"];
                for (n, at) in order.into_iter().enumerate() {
                    s.restore(all[at], &OPEN);
                    if n == 2 {
                        // It shows before it is sent.
                        assert_eq!(s.tree(s.space), whole, "{is_folder:?} {order:?} {at_once}");
                    }
                    if !at_once {
                        s.soon();
                    }
                }
                s.soon();
                assert_eq!(s.states(), [], "{is_folder:?} {order:?} {at_once}");
                assert_eq!(
                    s.on_site(s.space),
                    whole,
                    "{is_folder:?} {order:?} {at_once}"
                );
                s.assert_same(s.space, &whole);
                let sql = "SELECT count(*) FROM was_at";
                let left = s.store().db.query_row(sql, [], |row| row.get::<_, i64>(0));
                assert_eq!(left.unwrap(), 0);
            }
        }
    }
}

/// Jirst doesn't know any more for whom to keep it, so it may not open it either.
#[test]
fn kept_restricted_but_too_late() {
    for what in ["folder", "page", "copy"] {
        let mut s = paid();
        let top = s.page(s.space, "Top");
        let folder = s.it.wiki.folder(s.space, "Folder");
        let a = s.page(top, "A");
        s.it.wiki.restrict(top, "VIEW_RESTRICTED");
        let line = format!("PUT /wiki/api/v2/folders/{folder}/restriction-state");
        s.elsewhere(&line, json!({"state": "VIEW_RESTRICTED"}));
        s.ready();
        let it = if what == "folder" { folder } else { a };
        s.trash(&[it], &OPEN);
        s.send();
        s.elsewhere(&format!("DELETE /wiki/api/v2/pages/{top}"), Value::Null);
        match what {
            "copy" => {
                let with = CopyWith {
                    title: "Copy".into(),
                    ..CopyWith::default()
                };
                s.copy(a, &s.below(s.home(s.space)), &with, &OPEN);
            }
            _ => std::mem::drop(s.restore(it, &OPEN)),
        }
        s.it.wiki.forget_requests();
        s.send();
        assert_eq!((s.asks(), s.writes()), (vec![it], vec![]), "{what}");
        s.answer(Agreed::Keep);
        s.it.syncer.ahead += chrono::TimeDelta::minutes(11);
        s.send();
        assert_eq!((s.asks(), s.writes()), (vec![it], vec![]), "{what}");
        // That there is no way to keep it is the new question, so this is an answer.
        s.answer(Agreed::Open);
        s.soon();
        assert_eq!(s.states(), [], "{what}");
    }
}

/// What waits for an answer about something else doesn't ask the site all the time.
#[test]
fn waiting_without_asking() {
    let mut s = paid();
    let folder = s.it.wiki.folder(s.space, "Folder");
    let inside = s.page(folder, "In it");
    let line = format!("PUT /wiki/api/v2/folders/{folder}/restriction-state");
    s.elsewhere(&line, json!({"state": "VIEW_RESTRICTED"}));
    s.ready();
    s.trash(&[folder, inside], &OPEN);
    s.send();
    s.restore(folder, &OPEN);
    s.restore(inside, &OPEN);
    s.send();
    assert_eq!(s.asks(), [folder]);
    s.it.wiki.forget_requests();
    s.soon();
    assert_eq!(s.it.wiki.requests(), [""; 0]);

    // A new folder in a new folder that is refused.
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.it.wiki.folder(s.space, "F");
    s.ready();
    let (space, now) = (s.space, s.now());
    let outer = s.store().make_folder(space, None, "F", now).unwrap();
    let inner = s.store().make_folder(space, outer.ok(), "G", now).unwrap();
    let to = Target {
        space,
        parent: inner.ok(),
        before: None,
    };
    s.move_to(&[a], &to, &OPEN);
    s.send();
    assert_eq!(s.states()[0], WikiState::Refused(Why::FolderTaken));
    s.it.wiki.forget_requests();
    s.soon();
    assert_eq!(s.it.wiki.requests(), [""; 0]);
}

/// Next to the overview, where nothing is above it.
#[test]
fn restricted_folder_at_the_top() {
    let mut s = paid();
    let folder = s.it.wiki.folder(s.space, "Folder");
    s.ready();
    let home = s.home(s.space);
    let line = format!("PUT /wiki/rest/api/content/{folder}/move/after/{home}");
    s.elsewhere(&line, json!({}));
    let line = format!("PUT /wiki/api/v2/folders/{folder}/restriction-state");
    s.elsewhere(&line, json!({"state": "VIEW_RESTRICTED"}));
    s.it.only(Part::Compare);
    s.trash(&[folder], &OPEN);
    s.send();
    s.restore(folder, &OPEN);
    s.send();
    s.answer(Agreed::Keep);
    s.soon();
    assert_eq!(s.states(), []);
    let tree = s.it.store().tree(s.space).unwrap().rows;
    let new = tree.iter().find(|it| it.title == "Folder").unwrap();
    assert_eq!(new.parent, None);
    let line = format!("GET /wiki/api/v2/folders/{}", new.id);
    assert_eq!(s.kim.send(&line, Value::Null).0, 404);
}

/// The same person archives something in the browser while the answer of ours is lost.
#[test]
fn archive_task_of_the_browser() {
    let mut s = paid();
    let [a, b] = ["A", "B"].map(|it| s.page(s.space, it));
    s.ready();
    let now = s.now();
    s.store().archive(&[a], &OPEN, now).unwrap().unwrap();
    s.it.wiki.trouble(Trouble::LoseBefore);
    s.send();
    let body = json!({"pages": [{"id": b.to_string()}]});
    s.elsewhere("POST /wiki/rest/api/content/archive", body);
    s.finish();
    assert_eq!(s.states(), []);
    assert_eq!(s.on_site(s.space), ["Team Home"]);
}

/// After a stop between the two requests it is back, so where it was says nothing any more. While
/// it is still in the trash, that still counts.
#[test]
fn restore_that_is_taken_back() {
    for is_back in [true, false] {
        let mut s = paid();
        let top = s.page(s.space, "Top");
        let a = s.page(top, "A");
        s.ready();
        s.trash(&[a], &OPEN);
        s.send();
        s.restore(a, &OPEN);
        match is_back {
            true => s.it.wiki.trouble_at("/move/", Trouble::Refuse(400, "no")),
            false => std::mem::drop(s.page(s.space, "A")),
        }
        s.send();
        let edit = s.store().edits().unwrap().pop().unwrap();
        assert!(matches!(edit.state, WikiState::Refused(_)));
        s.store().drop_edit(edit.id).unwrap().unwrap();
        assert_eq!(s.store().was_at(a).unwrap().is_none(), is_back);
    }
}

/// Confluence doesn't have it yet, so it isn't in the row, also when a neighbour moves.
#[test]
fn what_waits_stays_out_of_the_rows() {
    let mut s = paid();
    let top = s.page(s.space, "Top");
    let (a, b) = (s.page(top, "A"), s.page(s.space, "B"));
    s.ready();
    let (home, over) = (s.home(s.space), s.home(s.other));
    let now = s.now();
    for id in [a, b] {
        let _ = s
            .store()
            .set_labels(id, &["one"], &[], now)
            .unwrap()
            .unwrap();
        let _ = s
            .store()
            .set_emoji(id, Some("1f600"), now)
            .unwrap()
            .unwrap();
    }
    s.it.syncer.refresh_children(home).unwrap();
    let there = s.store().content(top).unwrap().unwrap();
    s.it.syncer.below_follows(&there).unwrap();
    for id in [a, b] {
        let row = crate::wiki::store::read_content(&s.store().db, id)
            .unwrap()
            .unwrap();
        assert_eq!(row.extras.as_ref().unwrap().labels, [] as [String; 0]);
        assert_eq!(row.extras.unwrap().emoji, None);
        assert_eq!(
            s.store()
                .content(id)
                .unwrap()
                .unwrap()
                .extras
                .unwrap()
                .labels,
            ["one"]
        );
    }
    // The tree has both at once: where it goes, and what is around it.
    let to = s.below(over);
    s.move_to(&[a], &to, &OPEN);
    let tree = s.it.store().tree(s.other).unwrap();
    let moved = tree.rows.iter().find(|it| it.id == a).unwrap();
    assert_eq!((moved.level, moved.emoji.as_deref()), (1, Some("1f600")));
}

/// The text was written for those who can see the new place.
#[test]
fn text_behind_a_move_that_is_dropped() {
    for is_secret in [true, false] {
        let it = setup();
        it.wiki.plan(Plan::Paid);
        let id = it.wiki.page(it.space, "Plan", doc(&["a"]));
        let to = it.wiki.page(it.space, "To", doc(&["x"]));
        if is_secret {
            it.wiki.restrict(to, "VIEW_RESTRICTED");
        }
        let mut p = super::tests::Page::of(it, id);
        p.it.only(Part::Extras);
        let now = p.now();
        let target = Target {
            space: p.it.space,
            parent: Some(to),
            before: None,
        };
        let edit = p
            .store()
            .move_to(&[id], &target, &OPEN, now)
            .unwrap()
            .unwrap()[0];
        p.put(&["for a few"]);
        let comment = p.store().add_comment(id, &doc(&["too"]), None, now);
        comment.unwrap().unwrap();
        p.store().drop_edit(edit).unwrap().unwrap();
        p.finish();
        let stopped = is_secret.then_some(WikiState::Refused(Why::NotRestricted));
        assert_eq!(p.states(), Vec::from_iter(stopped), "the comment");
        match is_secret {
            true => {
                assert_eq!(p.site(), ["a"]);
                assert_eq!(p.draft_words().unwrap(), ["for a few"]);
            }
            false => assert_eq!(p.site(), ["for a few"]),
        }
    }
}

/// The list of Confluence is older than what this person did since.
#[test]
fn trash_with_what_waits() {
    let mut s = paid();
    let [old, lost, now, archived] =
        ["Old", "Lost", "Now", "Gone by"].map(|it| s.page(s.space, it));
    s.ready();
    s.trash(&[old, lost], &OPEN);
    s.finish();
    let space = s.space;
    let listed = |s: &mut Site| {
        let all = s
            .it
            .syncer
            .ask(|client| crate::wiki::calls::tree::trash(client, crate::wiki::Kind::Page, space));
        let all = s.store().in_trash(space, all.unwrap()).unwrap();
        all.iter().map(|it| it.id).collect::<Vec<_>>()
    };
    s.trash(&[now], &OPEN);
    let mut all = listed(&mut s);
    assert_eq!(all.remove(0), now, "what waits is first");
    all.sort();
    let mut wanted = [old, lost];
    wanted.sort();
    assert_eq!(all, wanted);
    s.restore(old, &OPEN);
    let at = s.now();
    s.store().delete_for_good(&[lost], at).unwrap();
    assert_eq!(listed(&mut s), [now]);
    // It went too long ago to be sure who could see it, so it asks, and it is there until then.
    s.finish();
    assert_eq!(s.states(), [WikiState::Asks]);
    let mut all = listed(&mut s);
    all.sort();
    let mut wanted = [old, now];
    wanted.sort();
    assert_eq!(all, wanted);

    // Something in the archive goes at once too.
    s.store().archive(&[archived], &OPEN, at).unwrap().unwrap();
    s.finish();
    assert_eq!(s.store().tree(space).unwrap().archived.len(), 1);
    s.trash(&[archived], &OPEN);
    assert!(s.store().tree(space).unwrap().archived.is_empty());
    s.finish();
    assert!(listed(&mut s).contains(&archived));
}

/// A page that nobody published yet has no change that could take it along.
#[test]
fn moving_a_draft() {
    let mut s = paid();
    let to = s.page(s.space, "To");
    s.ready();
    let (space, other, now) = (s.space, s.other, s.now());
    let spot = Spot {
        make: MakeAs::Page,
        space,
        parent: None,
    };
    let draft = s.store().start_draft(&spot, "New", now).unwrap().unwrap();
    let below = Spot {
        parent: Some(draft),
        ..spot
    };
    let child = s
        .store()
        .start_draft(&below, "Child", now)
        .unwrap()
        .unwrap();
    let parent = |s: &mut Site, id: u64| {
        let it = s.store().content(id).unwrap().unwrap();
        (it.space, it.parent)
    };
    let place = s.below(to);
    assert!(s.move_to(&[draft], &place, &OPEN).is_empty());
    assert_eq!(parent(&mut s, draft), (space, Some(to)));
    // What is below it goes along to another space.
    let home = s.home(other);
    let top = Target {
        space: other,
        parent: None,
        before: None,
    };
    s.move_to(&[draft], &top, &OPEN);
    assert_eq!(parent(&mut s, draft), (other, Some(home)));
    assert_eq!(parent(&mut s, child), (other, Some(draft)));
    assert!(s.states().is_empty());
}

/// The tree has the title that the page itself shows, also before Confluence has it.
#[test]
fn new_title_in_the_tree() {
    let mut s = paid();
    let page = s.page(s.space, "Old");
    s.ready();
    let (space, now) = (s.space, s.now());
    let title = |s: &mut Site| {
        let tree = s.store().tree(space).unwrap();
        let node = tree.rows.into_iter().find(|it| it.id == page);
        node.unwrap().title
    };
    let edit = s.store().rename(page, "New", now).unwrap().unwrap();
    assert_eq!(title(&mut s), "New");
    s.store().drop_edit(edit).unwrap().unwrap();
    assert_eq!(title(&mut s), "Old");

    // The same when its text isn't copied yet, and the old title takes the new one back.
    let id = page + 5000;
    let content = s.store().content(page).unwrap().unwrap();
    s.store().put_content(&[Content { id, ..content }]).unwrap();
    let title = |s: &mut Site| s.store().shown_title(id).unwrap().unwrap();
    s.store().rename(id, "New", now).unwrap().unwrap();
    assert_eq!(title(&mut s), "New");
    s.store().rename(id, "Old", now).unwrap();
    assert_eq!(title(&mut s), "Old");
}

/// Confluence only takes words in front for anything but one page, and those end with a space.
#[test]
fn copy_of_an_empty_folder() {
    let mut s = paid();
    let folder = s.it.wiki.folder(s.space, "Folder");
    s.ready();
    let with = CopyWith {
        title: "Copy of ".into(),
        ..CopyWith::default()
    };
    s.copy(folder, &s.below(s.home(s.space)), &with, &OPEN);
    s.finish();
    let there = s.tree(s.space);
    assert!(there.contains(&".Copy of Folder".into()), "{there:?}");
}

#[test]
fn first_title_that_is_taken() {
    let mut s = paid();
    let a = s.page(s.space, "A");
    s.ready();
    let space = s.space;
    let all = ["B", " a "].map(|it| (crate::wiki::Kind::Page, it.to_string()));
    let first = |s: &mut Site, except| s.store().first_taken(space, &all, except).unwrap();
    assert_eq!(first(&mut s, 0), Some((1, a)));
    assert_eq!(first(&mut s, a), None);
}
