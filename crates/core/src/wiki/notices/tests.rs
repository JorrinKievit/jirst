use std::time::Duration;

use serde_json::json;

use super::*;
use crate::{
    fake_wiki::{ACCOUNT_ID, FakeWiki, OTHER_ID, Plan, doc},
    notices::{NoticeStore, Which},
    wiki::{
        Store, Watched, WikiEvent,
        sync::{
            Part,
            tests::{Setup, setup},
        },
    },
};

const HOUR: Duration = Duration::from_secs(3600);

/// A copy that is complete, in the time of the site.
struct Site {
    it: Setup,
    me: FakeWiki,
    kim: FakeWiki,
}

/// `make` fills the site before it is copied.
fn site<T>(make: impl FnOnce(&FakeWiki, &FakeWiki, u64) -> T) -> (Site, T) {
    let it = setup();
    let (me, kim) = (it.wiki.clone(), it.wiki.other_person());
    let made = make(&me, &kim, it.space);
    let mut site = Site { it, me, kim };
    site.later();
    site.it.settle();
    site.it.events();
    site.later();
    (site, made)
}

impl Site {
    /// What happens from here on is after everything that the copy saw.
    fn later(&mut self) {
        self.me.wait(HOUR);
        self.it.syncer.ahead = self.me.now() - Utc::now();
    }

    fn store(&mut self) -> &mut Store {
        &mut self.it.syncer.store
    }

    /// Sync sees what changed.
    fn look(&mut self) {
        self.later();
        self.it.only(Part::Changes);
    }

    /// The ids and words, the oldest first.
    fn told(&mut self) -> Vec<(String, String)> {
        let mut all = self.all();
        all.reverse();
        all.into_iter().map(|it| (it.id, it.words)).collect()
    }

    fn all(&mut self) -> Vec<Notice> {
        let all = self.store().notice_groups(Which::default(), 999).unwrap();
        let mut all: Vec<Notice> = all.into_iter().flat_map(|it| it.notices).collect();
        all.sort_by_key(|it| std::cmp::Reverse(it.at));
        all
    }

    fn kinds(&mut self) -> Vec<News> {
        let mut all = self.all();
        all.reverse();
        let news = |it: Notice| match it.kind {
            NoticeKind::Page(news) => news,
            other => panic!("{other:?}"),
        };
        all.into_iter().map(news).collect()
    }

    fn watch(&mut self, watched: &Watched, on: bool) {
        let now = self.it.syncer.now();
        let _ = self.store().watch(watched, on, now).unwrap().unwrap();
        self.it.only(Part::Edits);
    }

    fn put_wishes(&mut self, change: impl FnOnce(&mut Wishes)) {
        let mut wishes = self.store().wishes().unwrap();
        change(&mut wishes);
        self.store().set_wishes(&wishes).unwrap();
    }
}

fn mention(who: &str) -> Value {
    json!({"type": "mention", "attrs": {"id": who, "text": "@Sam"}})
}

fn text(words: &str) -> Value {
    json!({"type": "text", "text": words})
}

fn line(content: Value) -> Value {
    json!({"type": "paragraph", "content": content})
}

fn whole(blocks: Value) -> Value {
    json!({"type": "doc", "version": 1, "content": blocks})
}

fn asks_me(before: &str) -> Value {
    whole(json!([
        line(json!([text(before)])),
        line(json!([mention(ACCOUNT_ID)]))
    ]))
}

fn task(local: &str, who: &str, words: &str) -> Value {
    whole(
        json!([{"type": "taskList", "attrs": {"localId": "list"}, "content": [
        {"type": "taskItem", "attrs": {"localId": local, "state": "TODO"},
            "content": [mention(who), text(words)]}]}]),
    )
}

fn comment(wiki: &FakeWiki, page: u64, doc: Value, parent: Option<u64>) -> u64 {
    let mut body = json!({"pageId": page.to_string(),
        "body": {"representation": "atlas_doc_format", "value": doc.to_string()}});
    if let Some(parent) = parent {
        body = json!({"parentCommentId": parent.to_string(), "body": body["body"]});
    }
    let (status, answer) = wiki.send("POST /wiki/api/v2/footer-comments", body);
    assert_eq!(status, 201, "{answer}");
    answer["id"].as_str().unwrap().parse().unwrap()
}

#[test]
fn first_copy_is_quiet() {
    let (mut s, _) = site(|me, kim, space| {
        for n in 0..300 {
            let page = kim.page(space, &format!("Page {n}"), asks_me("x"));
            comment(kim, page, asks_me("y"), None);
        }
        let mine = me.page(space, "Mine", doc(&["a"]));
        kim.publish(mine, asks_me("b"));
    });
    assert_eq!(s.told(), []);
    for part in [Part::Compare, Part::Comments, Part::Extras, Part::Texts] {
        s.it.only(part);
    }
    // A second copy is a first one.
    s.store().copy_again().unwrap();
    s.it.restart();
    s.it.only(Part::Compare);
    assert_eq!(s.told(), []);
}

#[test]
fn mention_stays() {
    let (mut s, page) = site(|_, kim, space| kim.page(space, "Plan", doc(&["a"])));
    for n in 0..10 {
        s.kim.publish(page, asks_me(&format!("change {n}")));
        s.look();
    }
    let all = s.all();
    assert_eq!(all.len(), 1);
    assert_eq!(
        all[0].kind,
        NoticeKind::Page(News::Mentioned { comment: None })
    );
    assert_eq!(all[0].words, "mentioned you on this page");
    let by = all[0].by.as_ref().unwrap();
    assert_eq!((&*by.id, &*by.name), (OTHER_ID, "Kim Kindly"));
    assert!(all[0].direct && !all[0].read);
}

#[test]
fn mention_moves() {
    let old = whole(json!([
        line(json!([mention(ACCOUNT_ID)])),
        line(json!([text("x")]))
    ]));
    let new = asks_me("x");
    let (mut s, page) = site(|_, kim, space| kim.page(space, "Plan", old));
    s.kim.publish(page, new);
    s.look();
    assert_eq!(s.told(), []);
}

/// The copy has no text of it, so nobody can say what it had before.
#[test]
fn mention_without_a_text_before() {
    let (mut s, [theirs, mine]) =
        site(|_, kim, space| ["Theirs", "Mine"].map(|title| kim.page(space, title, doc(&["a"]))));
    s.store().db.execute("DELETE FROM text", []).unwrap();
    s.kim.publish(theirs, asks_me("b"));
    s.me.publish(mine, asks_me("b"));
    s.look();
    let ids: Vec<u64> = s.all().iter().map(|it| it.item).collect();
    assert_eq!(ids, [theirs]);
}

#[test]
fn my_own_change_elsewhere() {
    let (mut s, page) = site(|me, _, space| me.page(space, "Mine", doc(&["a"])));
    s.watch(&Watched::Space(s.it.space), true);
    s.me.publish(page, asks_me("b"));
    comment(&s.me, page, asks_me("c"), None);
    let new = s.me.page(s.it.space, "Another", asks_me("d"));
    s.me.publish(new, task("t", ACCOUNT_ID, "mine"));
    s.look();
    assert_eq!(s.told(), []);
}

#[test]
fn changes_of_pages_that_i_follow() {
    let (mut s, [mine, theirs]) = site(|me, kim, space| {
        [
            me.page(space, "Mine", doc(&["a"])),
            kim.page(space, "Theirs", doc(&["a"])),
        ]
    });
    s.kim.publish(mine, doc(&["b"]));
    s.kim.publish(theirs, doc(&["b"]));
    s.look();
    let all = s.all();
    assert_eq!(all.len(), 1);
    assert_eq!(
        (all[0].item, &*all[0].words, all[0].direct),
        (mine, "changed this page", false)
    );

    // Saving again gives the last one, and one that was read stays.
    s.kim.publish(mine, doc(&["c"]));
    s.look();
    let newer = s.all();
    assert_eq!(newer.len(), 1);
    assert!(newer[0].at > all[0].at);
    let now = s.it.syncer.now();
    s.store().visit(mine, now).unwrap();
    assert_eq!(s.store().unread().unwrap(), (0, 0));
    s.kim.publish(mine, doc(&["d"]));
    s.look();
    assert_eq!((s.all().len(), s.store().unread().unwrap()), (2, (0, 1)));

    // Someone who wrote on it once, and one who watches it from now on.
    s.watch(&Watched::Content(theirs), true);
    s.kim.publish(theirs, doc(&["c"]));
    s.look();
    assert_eq!(s.all()[0].item, theirs);
}

/// Also a page that this person made: they said that they don't want to hear about it.
#[test]
fn stops_watching() {
    let (mut s, page) = site(|me, _, space| me.page(space, "Mine", doc(&["a"])));
    s.watch(&Watched::Content(page), false);
    s.kim.publish(page, doc(&["b"]));
    s.kim.comment(page, "hello");
    s.look();
    assert_eq!(s.told(), []);
    // The hourly answer doesn't have it, and changes nothing.
    s.it.only(Part::Watched);
    s.kim.publish(page, asks_me("c"));
    s.look();
    assert_eq!(s.kinds(), [News::Mentioned { comment: None }]);
    // They watch it again in the browser.
    let line = format!("POST /wiki/rest/api/user/watch/content/{page}");
    let (status, answer) = s.me.send(&line, json!({}));
    assert!(status < 300, "{answer}");
    s.it.only(Part::Watched);
    s.kim.publish(page, doc(&["d"]));
    s.look();
    assert_eq!(s.kinds()[1], News::Changed);
}

/// Search is behind, and doesn't undo what someone chose here a moment ago.
#[test]
fn chosen_just_before_the_answer() {
    let (mut s, [mine, theirs]) = site(|me, kim, space| {
        let mine = me.page(space, "Mine", doc(&["a"]));
        let line = format!("POST /wiki/rest/api/user/watch/content/{mine}");
        assert!(me.send(&line, json!({})).0 < 300);
        [mine, kim.page(space, "Theirs", doc(&["a"]))]
    });
    s.it.only(Part::Watched);
    s.me.search_lags(Duration::from_secs(30));
    s.watch(&Watched::Content(mine), false);
    s.watch(&Watched::Content(theirs), true);
    s.it.only(Part::Watched);
    for _ in 0..2 {
        s.kim.publish(mine, doc(&["b"]));
        s.kim.publish(theirs, doc(&["b"]));
        s.look();
        s.it.only(Part::Watched);
    }
    let all = s.all();
    assert!(
        !all.is_empty() && all.iter().all(|it| it.item == theirs),
        "{all:?}"
    );
}

#[test]
fn comments() {
    let (mut s, [mine, watched, other]) = site(|me, kim, space| {
        let watched = kim.page(space, "Watched", doc(&["a"]));
        me.send(
            &format!("POST /wiki/rest/api/user/watch/content/{watched}"),
            json!({}),
        );
        let other = kim.page(space, "Other", doc(&["a"]));
        [me.page(space, "Mine", doc(&["a"])), watched, other]
    });
    let on_mine = s.kim.comment(mine, "on yours");
    let on_watched = s.kim.comment(watched, "on theirs");
    s.kim.comment(other, "on another");
    let by_me = s.me.comment(other, "what I say");
    s.look();
    let is_direct = |s: &mut Site, id: u64| {
        let all = s.all();
        let found = all.iter().find(|it| it.id.ends_with(&format!(":{id}")));
        found.map(|it| (it.direct, it.words.clone()))
    };
    assert_eq!(is_direct(&mut s, on_mine), Some((true, "on yours".into())));
    assert_eq!(
        is_direct(&mut s, on_watched),
        Some((false, "on theirs".into()))
    );
    assert_eq!(s.all().len(), 2);

    // An answer to me, one after mine to the same comment, and one that mentions me.
    let first = comment(&s.kim, other, doc(&["yes"]), Some(by_me));
    let theirs = comment(&s.kim, other, doc(&["question"]), None);
    comment(&s.kim, other, doc(&["nobody asked"]), Some(theirs));
    comment(&s.me, other, doc(&["my answer"]), Some(theirs));
    let after = comment(&s.kim, other, doc(&["thanks"]), Some(theirs));
    let asked = comment(&s.kim, other, asks_me("you?"), None);
    s.look();
    let wanted = [
        News::Replied { comment: first },
        News::Replied { comment: after },
        News::Mentioned {
            comment: Some(asked),
        },
    ];
    assert_eq!(s.kinds()[2..], wanted);

    // A correction isn't news. A mention that comes with one is.
    for (doc, count) in [(doc(&["corrected"]), 5), (asks_me("corrected"), 6)] {
        let number = count - 3;
        let body = json!({"version": {"number": number},
            "body": {"representation": "atlas_doc_format", "value": doc.to_string()}});
        let line = format!("PUT /wiki/api/v2/footer-comments/{theirs}");
        let (status, answer) = s.kim.send(&line, body);
        assert_eq!(status, 200, "{answer}");
        s.look();
        assert_eq!(s.all().len(), count);
    }

    // One that is deleted takes its notice along.
    let line = format!("DELETE /wiki/api/v2/footer-comments/{on_mine}");
    s.kim.send(&line, Value::Null);
    s.it.only(Part::Comments);
    assert_eq!(is_direct(&mut s, on_mine), None);
}

#[test]
fn resolved_and_reopened() {
    let (mut s, (mine, theirs)) = site(|me, kim, space| {
        let page = kim.page(space, "Plan", doc(&["one two"]));
        let mine = me.inline_comment(page, "one", "why?");
        (mine, kim.inline_comment(page, "two", "hm"))
    });
    for id in [mine, theirs] {
        for (number, resolved) in [(2, true), (3, false), (4, true)] {
            let line = format!("PUT /wiki/api/v2/inline-comments/{id}");
            // Only a new text makes a version, so the number can stay behind.
            let body = |number: u64| json!({"version": {"number": number}, "resolved": resolved});
            let sent = (2..=number).any(|it| s.kim.send(&line, body(it)).0 == 200);
            assert!(sent);
            s.later();
            for _ in 0..2 {
                s.it.only(Part::Comments);
            }
        }
    }
    let words: Vec<String> = s.told().into_iter().map(|it| it.1).collect();
    let wanted = ["resolved your comment", "opened your comment again"];
    assert_eq!(words, [wanted[0], wanted[1], wanted[0]]);
    assert!(s.all().iter().all(|it| it.direct));
}

#[test]
fn action_items() {
    let (mut s, page) = site(|_, kim, space| kim.page(space, "Plan", doc(&["a"])));
    s.kim.publish(page, task("t1", OTHER_ID, "not yours"));
    s.look();
    s.kim.publish(page, task("t1", ACCOUNT_ID, "call them"));
    s.look();
    // One notice, although it is a mention too. Pasted, it has another id.
    let all = s.all();
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].kind, NoticeKind::Page(News::Task));
    assert!(all[0].direct && all[0].words.contains("call them"));
    s.kim.publish(page, task("t2", ACCOUNT_ID, "call them"));
    s.look();
    assert_eq!(s.all().len(), 1);
}

/// The copy didn't have the text, so all of them look new. One that is done isn't given to anyone.
#[test]
fn done_items_are_not_given() {
    let (mut s, page) = site(|_, kim, space| kim.page(space, "Plan", doc(&["a"])));
    let mut both = task("t1", ACCOUNT_ID, "long done");
    both["content"][0]["content"][0]["attrs"]["state"] = json!("DONE");
    let open = task("t2", ACCOUNT_ID, "still open")["content"][0]["content"][0].clone();
    both["content"][0]["content"]
        .as_array_mut()
        .unwrap()
        .push(open);
    s.kim.publish(page, both);
    s.look();
    let words: Vec<String> = s.told().into_iter().map(|it| it.1).collect();
    assert_eq!(words.len(), 1, "{words:?}");
    assert!(words[0].contains("still open"));
}

#[test]
fn new_pages_in_a_space() {
    let (mut s, _) = site(|_, _, _| ());
    let space = s.it.space;
    s.kim.page(space, "Before", doc(&["a"]));
    s.look();
    assert_eq!(s.told(), []);
    // In the browser, so sync has to find it.
    let line = "POST /wiki/rest/api/user/watch/space/AB";
    let (status, answer) = s.me.send(line, json!({}));
    assert!(status < 300, "{answer}");
    s.it.only(Part::Watched);
    let page = s.kim.page(space, "Quotes", doc(&["a"]));
    let post = s.kim.blog(space, "News", doc(&["a"]));
    s.look();
    let told = s.told();
    let wanted = [
        (format!("wiki:new:{page}"), "made this".to_string()),
        (format!("wiki:new:{post}"), "posted this".into()),
    ];
    assert_eq!(told, wanted);
    // Off for this space, and only for that.
    s.put_wishes(|wishes| wishes.own(space).posted = Wish::Nothing);
    s.kim.page(space, "Quiet", doc(&["a"]));
    s.look();
    assert_eq!(s.told().len(), 2);
    // Turning it on doesn't bring back what was missed.
    s.put_wishes(|wishes| drop(wishes.spaces.remove(&space)));
    s.it.only(Part::Compare);
    assert_eq!(s.told().len(), 2);
}

#[test]
fn likes_once_a_day() {
    let (mut s, page) = site(|me, _, space| me.page(space, "Mine", doc(&["a"])));
    let line = format!("PUT /wiki/rest/api/relation/like/from/user/current/to/content/{page}");
    // My own like is no news.
    s.me.send(&line, json!({}));
    s.it.only(Part::Extras);
    assert_eq!(s.told(), []);
    s.kim.send(&line, json!({}));
    s.it.only(Part::Extras);
    let all = s.all();
    assert_eq!(all.len(), 1);
    assert_eq!(
        (&*all[0].words, &all[0].by, all[0].direct),
        ("1 person likes this page", &None, false)
    );
    let again = |s: &mut Site| {
        for method in ["DELETE", "PUT"] {
            s.kim.send(&line.replace("PUT", method), json!({}));
            s.it.only(Part::Extras);
        }
        s.all().len()
    };
    assert_eq!(again(&mut s), 1);
    let day = "UPDATE notice SET at = at - 86400000";
    s.store().db.execute(day, []).unwrap();
    assert_eq!(again(&mut s), 2);
}

/// A page that this person lost takes its notices along, and doesn't tell them again.
#[test]
fn gone_and_back() {
    let (mut s, page) = site(|_, kim, space| kim.page(space, "Plan", doc(&["a"])));
    s.kim.publish(page, asks_me("b"));
    comment(&s.kim, page, asks_me("c"), None);
    s.look();
    assert_eq!(s.all().len(), 2);
    s.kim.plan(Plan::Paid);
    s.kim.restrict(page, "VIEW_RESTRICTED");
    s.it.only(Part::Compare);
    let count = "SELECT count(*) FROM notice";
    let count = |s: &mut Site| {
        s.store()
            .db
            .query_row(count, [], |row| row.get::<_, i64>(0))
    };
    assert_eq!(count(&mut s).unwrap(), 0);
    s.kim.restrict(page, "OPEN");
    for part in [Part::Compare, Part::Comments] {
        s.it.only(part);
    }
    assert!(s.store().text(page).unwrap().is_some());
    assert_eq!(count(&mut s).unwrap(), 0);
    let new = comment(&s.kim, page, asks_me("d"), None);
    s.look();
    assert_eq!(s.kinds(), [News::Mentioned { comment: Some(new) }]);
}

/// What is older than any notice isn't news when a page comes back, or is shared for the first time.
#[test]
fn back_after_months() {
    let (mut s, [page, hidden]) = site(|me, kim, space| {
        me.set_now(Utc::now() - TimeDelta::days(100));
        kim.plan(Plan::Paid);
        let hidden = kim.page(space, "Hidden", doc(&["a"]));
        kim.restrict(hidden, "VIEW_RESTRICTED");
        [kim.page(space, "Plan", doc(&["a"])), hidden]
    });
    for page in [page, hidden] {
        s.kim.publish(page, asks_me("b"));
        comment(&s.kim, page, asks_me("c"), None);
    }
    s.look();
    s.me.set_now(Utc::now());
    s.kim.restrict(page, "VIEW_RESTRICTED");
    s.later();
    s.it.only(Part::Compare);
    for page in [page, hidden] {
        s.kim.restrict(page, "OPEN");
    }
    for part in [Part::Compare, Part::Comments] {
        s.it.only(part);
    }
    for page in [page, hidden] {
        assert!(s.store().text(page).unwrap().is_some());
    }
    assert_eq!(s.told(), []);
}

#[test]
fn two_weeks_away() {
    let (mut s, [mine, theirs]) = site(|me, kim, space| {
        [
            me.page(space, "Mine", doc(&["a"])),
            kim.page(space, "Theirs", doc(&["a"])),
        ]
    });
    s.me.wait(HOUR * 24 * 14);
    s.kim.publish(mine, asks_me("b"));
    s.kim.publish(theirs, asks_me("b"));
    for n in 0..5 {
        s.kim.comment(mine, &format!("comment {n}"));
    }
    s.later();
    s.it.restart();
    for part in [Part::Compare, Part::Changes, Part::Comments, Part::Texts] {
        s.it.syncer.wake(part);
    }
    s.it.settle();
    let events = |s: &Site| {
        let all = s.it.events().into_iter();
        let all = all.filter_map(|it| match it {
            WikiEvent::Notices { new, is_first } => Some((new, is_first)),
            _ => None,
        });
        all.collect::<Vec<_>>()
    };
    let told = events(&s);
    assert_eq!(told.len(), 1, "{told:?}");
    // Two mentions, five comments and one change.
    assert_eq!((told[0].0.len(), told[0].1), (8, true));
    assert_eq!(s.all().len(), 8);
    let ids = told[0].0.clone();

    // Nobody showed them, so the next start does. After that they are never told again.
    s.it.restart();
    s.it.only(Part::Changes);
    s.it.restart();
    s.it.syncer.wake(Part::Changes);
    s.it.settle();
    assert_eq!(events(&s), [(ids.clone(), true)]);
    s.store().told(&ids, Some("tag")).unwrap();
    let mut both = vec![mine, theirs];
    both.sort();
    assert_eq!(s.store().desktop_tags().unwrap(), [("tag".into(), both)]);
    s.it.restart();
    s.it.syncer.wake(Part::Changes);
    s.it.settle();
    assert_eq!(events(&s), []);
    s.kim.comment(mine, "one more");
    s.later();
    s.it.syncer.wake(Part::Changes);
    s.it.settle();
    let told = events(&s);
    assert_eq!((told.len(), told[0].0.len(), told[0].1), (1, 1, false));

    assert_eq!(s.store().finished_tags().unwrap(), Vec::<String>::new());
    s.store().mark_read(&[mine, theirs], None).unwrap();
    assert_eq!(s.store().finished_tags().unwrap(), ["tag"]);
}

#[test]
fn old_wishes() {
    let wishes: Wishes = serde_json::from_str(r#"{"changed": "Nothing"}"#).unwrap();
    let wanted = Wishes {
        changed: Wish::Nothing,
        ..Wishes::default()
    };
    assert_eq!(wishes, wanted);
}
