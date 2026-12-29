//! Comments that a customer can read, and those that nobody outside may ever see.

use super::*;
use crate::{
    ask::{Ask, Page, Questions},
    fake_jira::REQUEST,
    model::{RefKind, Reference},
};

/// AB-1 is a request from a customer, AB-2 is in the same service space and isn't one.
fn setup() -> Setup {
    let mut s = super::setup();
    for id in 1..=2 {
        let space = json!({"id": "1", "key": "AB", "projectTypeKey": "service_desk"});
        s.fake.set_field(id, "project", space);
    }
    s.fake
        .set_field(1, REQUEST, json!({"requestType": {"id": "1"}}));
    let store = &mut s.syncer.store;
    let field = Reference {
        kind: RefKind::Field,
        id: REQUEST.into(),
        name: "Request Type".into(),
        json: json!({"schema": {"custom": "com.atlassian.servicedesk:vp-origin"}}),
    };
    store.replace_references(RefKind::Field, &[field]).unwrap();
    let items = s.syncer.client.work_items(&[1, 2]).unwrap();
    s.syncer.store.save_work_items(&items).unwrap();
    s
}

fn note(text: &str) -> Change {
    Change::AddNote { text: text.into() }
}

fn reply(body: &str) -> Change {
    Change::AddComment {
        body: text(body),
        to_customer: true,
        reply_to: None,
    }
}

fn ask(s: &Setup) -> Ask {
    Ask::new(s.fake.client(), &account()).leaving(s.syncer.forms.learned.clone(), None)
}

const NOTES: &str = "POST /rest/servicedeskapi/request/1/comment";
const COMMENTS: &str = "POST /rest/api/3/issue/1/comment";

impl Setup {
    /// The comments on AB-1 in Jira that a customer reads.
    fn for_customer(&self) -> Vec<String> {
        let item = self.fake.get_item(1);
        let all = item["fields"]["comment"]["comments"].as_array().unwrap();
        let seen = all.iter().filter(|it| it["jsdPublic"] != false);
        seen.map(|it| adf::plain(&it["body"])).collect()
    }

    fn refuses(&mut self, item: u64, change: Change) -> EditError {
        let store = &mut self.syncer.store;
        store.add_edit(item, change, Utc::now()).unwrap_err()
    }

    /// Forgets that AB-1 is one, as a copy does that is a moment old.
    fn forget_request(&mut self) {
        let mut item = self.syncer.store.work_item_in_jira(1).unwrap().unwrap();
        item.fields.as_object_mut().unwrap().remove(REQUEST);
        self.syncer.store.save_work_items(&[item]).unwrap();
    }
}

#[test]
fn only_on_purpose() {
    let mut s = setup();
    assert!(matches!(s.refuses(1, say("Hi")), EditError::ServiceSpace));
    let store = &mut s.syncer.store;
    let moved = store.add_move(1, go("1", "2"), Some(say("Hi")), Utc::now());
    assert!(matches!(moved, Err(EditError::ServiceSpace)));
    assert_eq!(s.edits(), []);
    // One saved by an older Jirst has no choice in it.
    let old: Change = serde_json::from_value(json!({"AddComment": {"body": {}}})).unwrap();
    assert!(matches!(s.refuses(1, old), EditError::ServiceSpace));

    // The local copy can be behind, so it is looked at again before it goes.
    s.forget_request();
    s.add(1, say("Hi"));
    s.send().unwrap();
    assert_eq!(s.writes(), Vec::<String>::new());
    assert_eq!(s.reason(), "Jira would show this comment to the customer");

    let mut s = setup();
    s.add(1, reply("Hello"));
    s.send().unwrap();
    assert_eq!(s.writes(), [COMMENTS]);
    assert_eq!(s.for_customer(), ["Old", "Hello"]);
}

/// An answer for the customer never goes below an internal note.
#[test]
fn reply_to_a_note() {
    let mut s = setup();
    let mut inside = comment("8", ACCOUNT_ID, text("Inside"));
    inside["jsdPublic"] = json!(false);
    let old = comment("7", ACCOUNT_ID, text("Old"));
    let all = json!({"comments": [old, inside]});
    s.fake.set_field(1, "comment", all);
    for to in ["7", "8"] {
        let mut change = reply("Hello");
        if let Change::AddComment { reply_to, .. } = &mut change {
            *reply_to = Some(to.into());
        }
        s.add(1, change);
    }
    s.send().unwrap();
    s.send_after(400).unwrap();
    let item = s.fake.get_item(1);
    let all = item["fields"]["comment"]["comments"].as_array().unwrap();
    let parents: Vec<_> = all[2..].iter().map(|it| it["parentId"].clone()).collect();
    assert_eq!(parents, [json!(7), Value::Null]);
}

/// Without the field we can't tell, and then it could be a customer.
#[test]
fn unknown_is_a_request() {
    let mut s = setup();
    let store = &mut s.syncer.store;
    store.replace_references(RefKind::Field, &[]).unwrap();
    assert!(matches!(s.refuses(2, say("Hi")), EditError::ServiceSpace));
}

#[test]
fn not_a_request() {
    let mut s = setup();
    s.add(2, say("Hi"));
    assert!(matches!(s.refuses(2, note("Hi")), EditError::NoRequest));
    s.send().unwrap();
    assert_eq!(s.writes(), ["POST /rest/api/3/issue/2/comment"]);
}

#[test]
fn note_stays_inside() {
    for trouble in [
        None,
        Some(Trouble::Refuse(400, "No")),
        Some(Trouble::LoseBefore),
        Some(Trouble::LoseAfter),
        Some(Trouble::DoAndAnswer(504)),
        Some(Trouble::Refuse(503, "Busy")),
    ] {
        let mut s = setup();
        s.add(1, note("Secret *plan*"));
        trouble.into_iter().for_each(|it| s.fake.trouble(it));
        s.send().unwrap();
        s.restart();
        for edit in s.edits().iter().filter(|it| it.is_refused()) {
            s.syncer.store.retry_edit(edit.id, None).unwrap();
        }
        s.send_after(1000).unwrap();
        assert_eq!(s.edits(), [], "{trouble:?}");
        for (line, body) in s.fake.writes() {
            assert_eq!(line, NOTES);
            assert_eq!(body, json!({"body": r"Secret \*plan\*", "public": false}));
        }
        assert_eq!(
            s.comments_in_jira(),
            ["Old", "Secret *plan*"],
            "{trouble:?}"
        );
        assert_eq!(s.for_customer(), ["Old"]);
    }
}

/// A note that is changed before it goes stays a note.
#[test]
fn unsent_note() {
    let mut s = setup();
    s.add(1, note("One"));
    let id = format!("edit-{}", s.edits()[0].id);
    let mut change = edit_comment(&id, "One", "**Two**");
    if let Change::EditComment { to_customer, .. } = &mut change {
        *to_customer = true;
    }
    s.add(1, change);
    assert!(s.edits()[0].change == note("Two"));
    let shown = s.shown(1).fields["comment"]["comments"][1].clone();
    assert_eq!(shown["jsdPublic"], false);
    s.send().unwrap();
    assert_eq!(
        (s.writes(), s.for_customer()),
        (vec![NOTES.into()], vec!["Old".into()])
    );

    // A refused comment can go once someone made it a reply to the customer.
    let mut s = setup();
    s.forget_request();
    s.add(1, say("Hello"));
    s.send().unwrap();
    assert_eq!(s.reason(), "Jira would show this comment to the customer");
    let mut change = edit_comment(&format!("edit-{}", s.edits()[0].id), "Hello", "Hello");
    if let Change::EditComment {
        to, to_customer, ..
    } = &mut change
    {
        (*to, *to_customer) = (text("Hello!"), true);
    }
    s.add(1, change);
    s.send().unwrap();
    assert_eq!(s.for_customer(), ["Old", "Hello!"]);

    // It isn't a request any more when it goes.
    let mut s = setup();
    s.add(1, note("One"));
    s.fake.set_field(1, REQUEST, Value::Null);
    s.send().unwrap();
    assert_eq!(s.writes(), Vec::<String>::new());
    assert!(s.reason().starts_with("This isn't a request"));
}

#[test]
fn edit_a_note() {
    let mut s = setup();
    let mut inside = comment("8", ACCOUNT_ID, text("Inside"));
    inside["jsdPublic"] = json!(false);
    let old = comment("7", ACCOUNT_ID, text("Old"));
    let all = json!({"comments": [old, inside]});
    s.fake.set_field(1, "comment", all);
    let items = s.syncer.client.work_items(&[1]).unwrap();
    s.syncer.store.save_work_items(&items).unwrap();
    s.add(1, edit_comment("8", "Inside", "Still inside"));
    s.send().unwrap();
    assert_eq!(s.comments_in_jira(), ["Old", "Still inside"]);
    assert_eq!(s.for_customer(), ["Old"]);

    // The other one is for the customer, so someone has to know that.
    let refused = s.refuses(1, edit_comment("7", "Old", "New"));
    assert!(matches!(refused, EditError::ServiceSpace));
    let mut change = edit_comment("7", "Old", "New");
    if let Change::EditComment { to_customer, .. } = &mut change {
        *to_customer = true;
    }
    s.add(1, change);
    s.send().unwrap();
    assert_eq!(s.for_customer(), ["New"]);

    // Someone made it a request in the meantime.
    let mut s = setup();
    s.forget_request();
    s.add(1, edit_comment("7", "Old", "New"));
    s.send().unwrap();
    assert_eq!(s.for_customer(), ["Old"]);
    assert_eq!(s.reason(), "Jira would show this comment to the customer");
}

#[test]
fn note_that_shows() {
    let shows = |s: &Setup| {
        let mut events = std::iter::from_fn(|| s.events.try_recv().ok());
        events.any(|it| matches!(it, SyncEvent::NoteShows { key } if key == "AB-1"))
    };
    let mut s = setup();
    s.add(1, note("Fine"));
    s.add(1, reply("Hello"));
    s.send().unwrap();
    assert!(!shows(&s));
    s.fake.show_notes();
    s.add(1, note("Oops"));
    s.send().unwrap();
    assert!(shows(&s));
    // Also when the answer was lost, and it doesn't go to the customer twice.
    s.add(1, note("Again"));
    s.fake.trouble(Trouble::LoseAfter);
    s.send().unwrap();
    assert!(!shows(&s));
    s.send_after(400).unwrap();
    assert!(shows(&s));
    assert_eq!(s.edits(), []);
    let all = s.for_customer();
    assert_eq!(all.iter().filter(|it| *it == "Again").count(), 1);
}

#[test]
fn note_once() {
    // The same words were there already, from us and from the customer's side.
    let mut s = setup();
    for change in [note("Same"), reply("Same")] {
        s.add(1, change);
        s.send().unwrap();
    }
    s.add(1, note("Same"));
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    assert_eq!(s.edits().len(), 1);
    // Not there yet, and Jira can still be working on it.
    s.send_after(60).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (1, 3));
    s.send_after(400).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 4));
    assert_eq!(s.comments_in_jira(), ["Old", "Same", "Same", "Same"]);

    // Jira saves it a minute after it said that it took too long.
    let mut s = setup();
    s.add(1, note("Late"));
    s.fake.trouble(Trouble::Refuse(504, "Too long"));
    s.send().unwrap();
    s.send_after(30).unwrap();
    assert_eq!(s.writes().len(), 1);
    let mut late = comment("99", ACCOUNT_ID, text("Late"));
    late["jsdPublic"] = json!(false);
    let old = comment("7", ACCOUNT_ID, text("Old"));
    s.fake
        .set_field(1, "comment", json!({"comments": [old, late]}));
    s.send_after(400).unwrap();
    assert_eq!((s.edits().len(), s.writes().len()), (0, 1));

    // Two with the same words are two, also when the first one is unclear.
    let mut s = setup();
    s.add(1, note("Twin"));
    s.add(1, note("Twin"));
    s.fake.trouble(Trouble::LoseBefore);
    s.send().unwrap();
    s.send_after(400).unwrap();
    s.send_after(800).unwrap();
    assert_eq!(s.edits(), []);
    assert_eq!(s.comments_in_jira(), ["Old", "Twin", "Twin"]);
}

#[test]
fn titles() {
    let mut s = setup();
    let path = "/wiki/api/v2/pages/123";
    let page = json!({"id": "123", "title": "Quote rules"});
    s.fake.set_answer(path, 200, page);
    let ask = ask(&s);
    assert_eq!(
        ask.page_title("123").unwrap().as_deref(),
        Some("Quote rules")
    );
    s.syncer.keep_learned().unwrap();
    let known = |s: &Setup| s.syncer.store.page_title("123").unwrap();
    assert_eq!(known(&s).as_deref(), Some("Quote rules"));
    // This person can't read it any more, or may not use Confluence. The sign-in is fine.
    for status in [401, 403, 404] {
        s.fake.set_answer(path, status, json!({}));
        assert_eq!(ask.page_title("123").unwrap(), None, "{status}");
    }
    s.syncer.keep_learned().unwrap();
    assert_eq!(known(&s), None);
    // It goes into an address.
    s.fake.forget_requests();
    assert_eq!(ask.page_title("1/../../x").unwrap(), None);
    assert!(s.fake.requests().is_empty());
}

#[test]
fn find_pages() {
    let s = setup();
    let found = |link: &str| {
        json!({"content": {"id": "123", "title": "Quote rules", "_links": {"webui": link}},
            "resultGlobalContainer": {"title": "Sales"}})
    };
    let all = [found("/spaces/S/pages/123/Q"), found("https://evil.com/x")];
    s.fake
        .set_answer("/wiki/rest/api/search", 200, json!({"results": all}));
    let ask = ask(&s);
    let page = Page {
        id: "123".into(),
        title: "Quote rules".into(),
        space: "Sales".into(),
        url: format!("{}/wiki/spaces/S/pages/123/Q", s.fake.address()),
    };
    assert_eq!(ask.find_pages("quote \"ru").unwrap(), [page]);
    ask.find_pages(" ").unwrap();
    let requests = s.fake.requests();
    let cql: Vec<_> = requests
        .iter()
        .filter_map(|it| Some(it.split_once(" cql=")?.1))
        .collect();
    assert_eq!(
        cql,
        [
            "type = page and title ~ \"quote*\" and title ~ \"ru*\" limit=20",
            "type = page order by lastmodified desc limit=20",
        ]
    );
}

/// Only for who can use Confluence on this site.
#[test]
fn has_confluence() {
    let mut s = setup();
    assert!(!s.syncer.store.has_confluence().unwrap());
    let path = "/wiki/api/v2/spaces";
    for (status, has) in [
        (200, true),
        (503, true),
        (401, false),
        (200, true),
        (404, false),
    ] {
        s.fake.set_answer(path, status, json!({"results": []}));
        s.syncer.refresh_references().unwrap();
        assert_eq!(s.syncer.store.has_confluence().unwrap(), has, "{status}");
    }
}
