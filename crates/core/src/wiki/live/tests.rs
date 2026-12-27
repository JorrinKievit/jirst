//! A live doc that someone types in, with Kim in the same one.

use chrono::TimeDelta;
use serde_json::{Value, json};

use super::*;
use crate::{
    edits::waiting_id,
    fake_wiki::{Trouble, doc},
    wiki::{
        Access, Allowed, Asked, Principal, Restrictions,
        edits::{
            Why,
            tests::{Page, live_doc, page, paragraphs},
        },
        merge::Choice,
        sync::{Halt, Part},
    },
};

struct Typing {
    writing: Writing,
    text: Text,
}

impl Typing {
    fn open(page: &mut Page) -> Typing {
        let id = page.id;
        Typing::on(page, id)
    }

    fn on(page: &mut Page, id: u64) -> Typing {
        let (writing, opened) = Writing::open(page.store(), id).unwrap().unwrap();
        let text = opened.text;
        Typing { writing, text }
    }

    /// The editor has this now, and stores it.
    fn types(&mut self, page: &mut Page, words: &[&str], goes: Goes) -> Result<bool, NotNow> {
        self.text.doc = doc(words);
        self.stores(page, goes)
    }

    fn stores(&mut self, page: &mut Page, goes: Goes) -> Result<bool, NotNow> {
        let now = page.now();
        let saved = self
            .writing
            .save_live(page.store(), &self.text, Some(goes), now)
            .unwrap();
        if let Some(text) = saved.0.text {
            self.text = text;
            self.writing.took();
        }
        saved.1
    }

    fn words(&self) -> Vec<String> {
        paragraphs(&self.text.doc)
    }
}

fn seconds(page: &mut Page, count: i64) {
    page.it.syncer.ahead += TimeDelta::seconds(count);
}

/// What sync does each time that it hears of an edit, or when one is due.
fn runs(page: &mut Page) {
    page.send();
}

#[test]
fn half_an_hour_of_typing() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    let before = page.versions();
    for at in 0..30 * 6 {
        let words = format!("a {at}");
        typing.types(&mut page, &[&words], Goes::Soon).unwrap();
        runs(&mut page);
        // Never long enough for a pause.
        seconds(&mut page, 10);
        runs(&mut page);
    }
    seconds(&mut page, 30);
    runs(&mut page);
    let made = page.versions() - before;
    assert!((5..=12).contains(&made), "{made}");
    assert_eq!(page.site(), ["a 179"]);
    page.assert_done();
}

#[test]
fn a_pause_or_leaving() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    typing.types(&mut page, &["a b"], Goes::Soon).unwrap();
    let edit = page.store().edits().unwrap().remove(0);
    assert!(edit.is_live() && edit.is_held(page.now()));
    seconds(&mut page, 29);
    runs(&mut page);
    assert_eq!(page.site(), ["a"]);
    let due = page.it.syncer.edits_due().unwrap();
    assert!(due.as_secs() <= 1, "{due:?}");
    seconds(&mut page, 2);
    runs(&mut page);
    assert_eq!(page.site(), ["a b"]);

    typing.types(&mut page, &["a b c"], Goes::Soon).unwrap();
    let id = page.id;
    page.store().live_goes(id).unwrap();
    runs(&mut page);
    assert_eq!(page.site(), ["a b c"]);
    // The last letters go along with leaving.
    typing.types(&mut page, &["a b c d"], Goes::Now).unwrap();
    runs(&mut page);
    assert_eq!(page.site(), ["a b c d"]);
    page.assert_done();
}

#[test]
fn both_type() {
    let mut page = live_doc(&["one", "two"]);
    let id = page.id;
    let mut typing = Typing::open(&mut page);
    typing
        .types(&mut page, &["one", "two mine"], Goes::Soon)
        .unwrap();
    page.kim.publish(id, doc(&["one kim", "two"]));
    page.it.look_open(id);
    // It comes in while mine still waits for a pause.
    typing.stores(&mut page, Goes::Soon).unwrap();
    assert_eq!(typing.words(), ["one kim", "two mine"]);
    seconds(&mut page, 31);
    runs(&mut page);
    assert_eq!(page.site(), ["one kim", "two mine"]);

    // The same line, in the same place.
    typing
        .types(&mut page, &["one mine", "two mine"], Goes::Soon)
        .unwrap();
    page.kim.publish(id, doc(&["one of Kim", "two mine"]));
    page.it.look_open(id);
    assert_eq!(page.states(), [WikiState::Conflict]);
    // Typing on doesn't hide that, and nothing goes out.
    typing
        .types(&mut page, &["one mine!", "two mine"], Goes::Now)
        .unwrap();
    assert_eq!(page.states(), [WikiState::Conflict]);
    page.finish();
    assert_eq!(page.site(), ["one of Kim", "two mine"]);
    let mut question = page.store().conflict(id).unwrap().unwrap();
    assert_eq!(question.both.len(), 1);
    question.choose(0, Choice::Each);
    let now = page.now();
    let (stored, is_solved) = typing
        .writing
        .solve(page.store(), &typing.text, &question, now)
        .unwrap();
    assert!(is_solved);
    let all = stored.text.unwrap();
    let all = paragraphs(&all.doc);
    assert!(all.contains(&"one mine!".to_string()) && all.contains(&"one of Kim".to_string()));
    page.finish();
    assert_eq!(page.site(), all);
}

/// Two changes on each of ten live docs. One is in conflict, and the others go.
#[test]
fn day_offline() {
    let mut page = live_doc(&["x"]);
    let space = page.it.space;
    let all: Vec<u64> = (0..10)
        .map(|at| {
            let text = json!({"representation": "atlas_doc_format",
                "value": doc(&["a", "b"]).to_string()});
            let body = json!({"spaceId": space.to_string(), "status": "current",
                "title": format!("Doc {at}"), "subtype": "live", "body": text});
            let (_, answer) = page.it.wiki.send("POST /wiki/api/v2/pages", body);
            answer["id"].as_str().unwrap().parse().unwrap()
        })
        .collect();
    page.it.only(Part::Changes);
    page.it.wiki.forget_requests();
    for round in ["first", "second"] {
        for id in &all {
            let mut typing = Typing::on(&mut page, *id);
            let words = ["a", &format!("b {round}")];
            typing.types(&mut page, &words, Goes::Now).unwrap();
            let now = page.now();
            page.store()
                .add_edit(
                    *id,
                    ("label", round),
                    json!({"from": false, "to": true}),
                    now,
                )
                .unwrap();
        }
    }
    page.kim.publish(all[3], doc(&["a", "b of Kim"]));
    page.finish();
    for id in &all {
        let wanted = if *id == all[3] {
            "b of Kim"
        } else {
            "b second"
        };
        assert_eq!(paragraphs(&page.it.wiki.text(*id)), ["a", wanted]);
    }
    let left = page.store().edits().unwrap();
    assert!(left.iter().all(|it| it.content == all[3]));
    assert_eq!(left[0].state, WikiState::Conflict);
    let asked = page.it.wiki.requests();
    for id in all.iter().filter(|it| **it != all[3]) {
        let line = format!("/content/{id}/label");
        let labels = asked
            .iter()
            .filter(|it| it.starts_with("POST") && it.contains(&line));
        assert_eq!(labels.count(), 2, "{asked:?}");
        let first = |part: &str| asked.iter().position(|it| it.starts_with(part));
        let text = first(&format!("PUT /wiki/api/v2/pages/{id}")).unwrap();
        assert!(text < first(&format!("POST /wiki/rest/api{line}")).unwrap());
    }
    page.it.only(Part::Extras);
    for id in all.iter().filter(|it| **it != all[3]) {
        let doc = page.store().content(*id).unwrap().unwrap();
        let mut labels = doc.extras.unwrap().labels;
        labels.sort();
        assert_eq!(labels, ["first", "second"]);
    }
}

fn steps(page: &mut Page) -> Vec<String> {
    let all = page.store().edits().unwrap().into_iter();
    all.map(|it| it.step).collect()
}

fn add_restriction(page: &mut Page) {
    let (id, now) = (page.id, page.now());
    let data = json!({"from": Value::Null, "to": Value::Null});
    page.store()
        .add_edit(id, (RESTRICT, ""), data, now)
        .unwrap();
}

/// What someone typed just before they restricted it, is for those people.
#[test]
fn restriction_goes_first() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    typing.types(&mut page, &["secret"], Goes::Soon).unwrap();
    add_restriction(&mut page);
    assert_eq!(steps(&mut page), [RESTRICT, PUBLISH]);
    let publish = page.store().edits().unwrap().pop().unwrap();
    assert!(publish.is_held(page.now()));
    // Typing on goes along with the same one.
    typing.types(&mut page, &["secrets"], Goes::Soon).unwrap();
    assert_eq!(steps(&mut page), [RESTRICT, PUBLISH]);
}

/// Also when the text waits for something else than a pause, and that stays as it was.
#[test]
fn restriction_goes_before_one_with_trouble() {
    for what in ["leaves", "error", "refused", "conflict"] {
        let mut page = live_doc(&["a"]);
        let mut typing = Typing::open(&mut page);
        let trouble = match what {
            "error" => Some((
                format!("GET /wiki/api/v2/pages/{}", page.id),
                Trouble::Refuse(500, "oops"),
            )),
            "refused" => Some((
                format!("PUT /wiki/api/v2/pages/{}", page.id),
                Trouble::Refuse(403, "no"),
            )),
            _ => None,
        };
        typing.types(&mut page, &["secret"], Goes::Now).unwrap();
        if let Some((line, trouble)) = trouble {
            page.it.wiki.trouble_at(&line, trouble);
            runs(&mut page);
        }
        if what == "conflict" {
            let id = page.id;
            page.kim.publish(id, doc(&["of Kim"]));
            page.it.look_open(id);
            assert_eq!(page.states(), [WikiState::Conflict]);
        }
        let before = page.store().edits().unwrap().remove(0);
        add_restriction(&mut page);
        assert_eq!(steps(&mut page), [RESTRICT, PUBLISH], "{what}");
        let after = page.store().edits().unwrap().remove(1);
        let same = WikiEdit {
            id: after.id,
            ..before
        };
        assert_eq!(after, same, "{what}");
        let id = page.id;
        assert_eq!(page.store().layers(id).unwrap().len(), 1);
    }
}

/// Everyone who can open the page sees its files. The order of the others stays.
#[test]
fn restriction_goes_before_pictures() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    let now = page.now();
    let bytes = crate::wiki::edits::FileBytes::Here(b"roof");
    let mark = page.store().keep_file("roof.png", bytes, now).unwrap();
    let picture = json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [
        {"type": "media", "attrs": {"type": "file", "id": waiting_id(&mark), "collection": "",
            "alt": "roof.png", "width": 4, "height": 3}}]});
    typing.text.doc["content"]
        .as_array_mut()
        .unwrap()
        .push(picture);
    typing.stores(&mut page, Goes::Soon).unwrap();
    assert_eq!(steps(&mut page), ["file", PUBLISH]);
    add_restriction(&mut page);
    assert_eq!(steps(&mut page), [RESTRICT, "file", PUBLISH]);
}

/// It was a live doc when the first text was typed, and a page when someone published the second.
#[test]
fn texts_keep_their_order() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    typing.types(&mut page, &["first"], Goes::Soon).unwrap();
    page.add("label", "red").unwrap();
    page.put(&["second"]);
    let before: Vec<_> = page.store().edits().unwrap();
    assert_eq!(before.len(), 3);
    add_restriction(&mut page);
    let all = page.store().edits().unwrap();
    let texts: Vec<_> = all.iter().filter(|it| it.step == PUBLISH).collect();
    assert_eq!(texts.len(), 2);
    assert!(texts[0].is_live() && !texts[1].is_live());
}

/// After "Discard" nothing is taken back any more.
#[test]
fn discarded_after_taking_back() {
    let mut page = live_doc(&["a"]);
    let id = page.id;
    let mut typing = Typing::open(&mut page);
    typing.types(&mut page, &["a b"], Goes::Soon).unwrap();
    let edit = page.store().edits().unwrap()[0].id;
    page.store().back_to_draft(edit).unwrap().unwrap();
    page.store().discard(id).unwrap();
    let mut typing = Typing::open(&mut page);
    let title = std::mem::take(&mut typing.text.title);
    let _ = typing.types(&mut page, &["new"], Goes::Soon);
    typing.text.title = title;
    typing.stores(&mut page, Goes::Now).unwrap();
    page.finish();
    assert_eq!(page.site(), ["new"]);
}

/// Only the person sends again what they took back, however they go on.
#[test]
fn taken_back_stays_here() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    typing.types(&mut page, &["a b"], Goes::Soon).unwrap();
    let edit = page.store().edits().unwrap()[0].id;
    page.store().back_to_draft(edit).unwrap().unwrap();
    for goes in [Goes::Soon, Goes::Now] {
        let _ = typing.types(&mut page, &["a b c"], goes);
        page.finish();
        assert_eq!((steps(&mut page), page.site()), (vec![], vec!["a".into()]));
    }
    let id = page.id;
    page.store().clear_remarks(id).unwrap();
    // An editor that opens on it doesn't send it either.
    let mut typing = Typing::open(&mut page);
    let _ = typing.types(&mut page, &["a b c d"], Goes::Now);
    page.finish();
    assert_eq!(page.site(), ["a"]);
    assert_eq!(page.draft_words().unwrap(), ["a b c d"]);
    typing.writing.sends();
    typing.types(&mut page, &["a b c d"], Goes::Now).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a b c d"]);
    // From there on it goes by itself again.
    typing.types(&mut page, &["a b"], Goes::Now).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a b"]);
    page.assert_done();
    // Nothing changed, so nothing waits.
    assert_eq!(typing.stores(&mut page, Goes::Now), Ok(false));
}

/// It had no title, so only the letters after it were a draft of this editor.
#[test]
fn taken_back_without_a_title() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    typing.types(&mut page, &["secret"], Goes::Soon).unwrap();
    let title = std::mem::take(&mut typing.text.title);
    let _ = typing.types(&mut page, &["secrets"], Goes::Soon);
    let edit = page.store().edits().unwrap()[0].id;
    page.store().back_to_draft(edit).unwrap().unwrap();
    typing.text.title = title;
    let _ = typing.stores(&mut page, Goes::Now);
    page.finish();
    assert_eq!(page.site(), ["a"]);
}

/// The words were meant for fewer people than can see it now.
#[test]
fn opened_to_everyone() {
    let mut page = live_doc(&["a"]);
    page.it.wiki.plan(crate::fake_wiki::Plan::Paid);
    let mut typing = Typing::open(&mut page);
    let me = crate::fake_wiki::ACCOUNT_ID;
    let (id, now) = (page.id, page.now());
    let closed = Restrictions {
        access: Access::Nothing,
        all: vec![Allowed {
            who: Principal::Person(me.into()),
            may_edit: true,
        }],
    };
    let both = (&Restrictions::default(), &closed);
    let done = page.store().restrict(id, both, me, false, now);
    let undo = done.unwrap().unwrap();
    typing.types(&mut page, &["secret"], Goes::Soon).unwrap();
    let _ = page.store().undo(&undo, now).unwrap().unwrap();
    let _ = typing.types(&mut page, &["secrets"], Goes::Now);
    page.finish();
    assert_eq!(page.site(), ["a"]);
    assert_eq!(page.draft_words().unwrap(), ["secrets"]);
}

/// A label doesn't wait until someone stops typing.
#[test]
fn others_dont_wait() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    typing.types(&mut page, &["a b"], Goes::Soon).unwrap();
    page.add("label", "red").unwrap();
    runs(&mut page);
    assert_eq!((page.states(), page.site()), (vec![], vec!["a b".into()]));
}

#[test]
fn refused_says_why() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    let line = format!("PUT /wiki/api/v2/pages/{}", page.id);
    page.it.wiki.trouble_at(&line, Trouble::Refuse(403, "no"));
    typing.types(&mut page, &["a b"], Goes::Now).unwrap();
    runs(&mut page);
    let refused = WikiState::Refused(Why::NotAllowed);
    assert_eq!(page.states(), std::slice::from_ref(&refused));
    let puts = page.puts();
    // It isn't sent each time that someone types, and keeps its reason.
    typing.types(&mut page, &["a b c"], Goes::Soon).unwrap();
    page.finish();
    assert_eq!((page.states(), page.puts()), (vec![refused], puts));
    let edit = page.store().edits().unwrap()[0].id;
    page.store().retry(edit).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a b c"]);
    page.assert_done();
}

#[test]
fn no_title() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    let title = std::mem::take(&mut typing.text.title);
    assert_eq!(
        typing.types(&mut page, &["a b"], Goes::Now),
        Err(NotNow::NoTitle)
    );
    page.finish();
    assert_eq!((page.states(), page.site()), (vec![], vec!["a".into()]));
    // It is a draft here until it has one.
    assert_eq!(page.draft_words().unwrap(), ["a b"]);
    typing.text.title = title;
    typing.stores(&mut page, Goes::Now).unwrap();
    page.finish();
    assert_eq!(page.site(), ["a b"]);
}

/// Confluence gives an error on this one. Someone who types on doesn't ask it each second.
#[test]
fn errors_wait() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    let line = format!("GET /wiki/api/v2/pages/{}", page.id);
    page.it.wiki.trouble_at(&line, Trouble::Refuse(500, "oops"));
    typing.types(&mut page, &["a b"], Goes::Now).unwrap();
    runs(&mut page);
    let first = page.store().edits().unwrap().remove(0);
    assert_eq!(first.tries, 1);
    seconds(&mut page, 1);
    typing.types(&mut page, &["a b c"], Goes::Soon).unwrap();
    let second = page.store().edits().unwrap().remove(0);
    assert_eq!((second.tries, second.next_try), (1, first.next_try));
    assert!(!second.is_held(page.now()), "someone may hear of this one");
}

/// The login ends while someone types. All of it is there, and only that account sends it.
#[test]
fn signed_out_while_typing() {
    let mut page = live_doc(&["a"]);
    let mut typing = Typing::open(&mut page);
    page.it.wiki.sign_out();
    typing.types(&mut page, &["a b"], Goes::Now).unwrap();
    assert!(matches!(page.send_in_vain(), Halt::Asked(Asked::SignIn)));
    typing.types(&mut page, &["a b c"], Goes::Now).unwrap();
    assert_eq!(page.states(), [WikiState::Waiting]);
    let account = crate::model::Account {
        account_id: "70121:someone".into(),
        display_name: "Someone".into(),
    };
    page.it.syncer.way.site = crate::wiki::WikiAsk::new(page.kim.client(), &account);
    page.send_in_vain();
    assert_eq!(page.puts(), 0);
}

/// A page keeps its draft until someone publishes it.
#[test]
fn a_page_has_none_of_this() {
    let mut page = page(&["a"]);
    let edit = page.put(&["a b"]);
    let edit = page.store().edit(edit).unwrap().unwrap();
    assert!(!edit.is_live() && !edit.is_held(page.now()));
}
