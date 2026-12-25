//! Links, logged time and people.

use chrono::FixedOffset;

use super::*;
use crate::{
    ask::{Ask, Questions},
    model::{RefKind, Reference},
};

const LONG_AGO: i64 = 1000;

fn blocks() -> Value {
    json!({"id": "10000", "name": "Blocks", "inward": "is blocked by", "outward": "blocks"})
}

fn end(id: u64) -> LinkEnd {
    let key = match is_new(id) {
        true => new_key(id),
        false => format!("AB-{id}"),
    };
    let shown = json!({"id": id.to_string(), "key": key, "fields": {"summary": "Other"}});
    LinkEnd { id, shown }
}

fn link(outward: bool, other: u64) -> Change {
    Change::Link {
        kind: blocks(),
        outward,
        other: end(other),
    }
}

fn unlink(id: &str, outward: bool, other: u64) -> Change {
    Change::Unlink {
        id: id.into(),
        outward,
        kind: blocks(),
        other: end(other),
    }
}

fn web(id: Option<u64>, url: &str, title: &str) -> Change {
    Change::WebLink {
        id,
        url: url.into(),
        title: title.into(),
    }
}

fn remove_web(link: &WebLink) -> Change {
    Change::RemoveWebLink {
        id: link.id,
        url: link.url.clone(),
        title: link.title.clone(),
    }
}

fn entry(minutes: i64, note: Option<&str>, left: Left) -> TimeEntry {
    TimeEntry {
        seconds: minutes * 60,
        started: "2026-12-24T09:00:00+01:00"
            .parse::<DateTime<FixedOffset>>()
            .unwrap(),
        note: note.map(text),
        left,
    }
}

fn log(minutes: i64, left: Left) -> Change {
    Change::LogTime(entry(minutes, None, left))
}

fn share(note: &str) -> Change {
    Change::Share {
        to: vec![person("kim").unwrap()],
        note: note.into(),
    }
}

fn watch(id: &str, on: bool) -> Change {
    let person = person(id).unwrap();
    Change::Watch { person, on }
}

fn left_to(from: i64, to: i64) -> Change {
    Change::Field {
        field: "timeestimate".into(),
        name: "Remaining estimate".into(),
        from: json!(from * 60),
        to: json!(to * 60),
    }
}

fn setup() -> Setup {
    let mut s = super::setup();
    s.fake.set_references(RefKind::LinkType, vec![blocks()]);
    let store = &mut s.syncer.store;
    let spaces = ["1", "2"].map(|id| Reference {
        kind: RefKind::Space,
        id: id.into(),
        name: "Space".into(),
        json: json!({"projectTypeKey": "software"}),
    });
    store.replace_references(RefKind::Space, &spaces).unwrap();
    s
}

impl Setup {
    /// The links of a work item, such as `blocks AB-2`.
    fn links(&self, key: &str) -> Vec<String> {
        let item = self.syncer.store.work_item(key).unwrap().unwrap();
        let links = item.fields["issuelinks"].as_array().cloned();
        let links = links.unwrap_or_default().into_iter().map(|link| {
            let (words, side) = match link["outwardIssue"].is_object() {
                true => ("outward", "outwardIssue"),
                false => ("inward", "inwardIssue"),
            };
            let words = link["type"][words].as_str().unwrap();
            format!("{words} {}", link[side]["key"].as_str().unwrap())
        });
        links.collect()
    }

    fn link_id(&self, id: u64) -> String {
        let link = &self.shown(id).fields["issuelinks"][0]["id"];
        link.as_str().unwrap().into()
    }

    fn web(&self) -> Vec<WebLink> {
        self.syncer.store.web_links(1).unwrap()
    }

    /// Minutes of each entry, spent in total, and left.
    fn time(&self) -> (Vec<i64>, i64, i64) {
        times(&self.shown(1).fields)
    }

    fn time_in_jira(&self) -> (Vec<i64>, i64, i64) {
        times(&self.fake.get_item(1)["fields"])
    }

    fn entry(&self, at: usize) -> (String, Value) {
        let entry = self.shown(1).fields["worklog"]["worklogs"][at].clone();
        (entry["id"].as_str().unwrap().into(), entry)
    }

    fn edit_time(&mut self, at: usize, to: TimeEntry) {
        let (id, from) = self.entry(at);
        self.add(1, Change::EditTime { id, from, to });
    }

    fn remove_time(&mut self, at: usize, left: Left) {
        let (id, from) = self.entry(at);
        self.add(1, Change::RemoveTime { id, from, left });
    }

    fn last_body(&self) -> Value {
        self.fake.writes().pop().unwrap().1
    }

    /// Whether everything arrived, and we show what Jira has.
    fn is_settled(&self) {
        assert_eq!(self.edits(), vec![]);
        assert_eq!(self.time(), self.time_in_jira());
    }
}

fn times(fields: &Value) -> (Vec<i64>, i64, i64) {
    let minutes = |value: &Value| value.as_i64().unwrap_or(0) / 60;
    let entries = fields["worklog"]["worklogs"].as_array();
    let entries = entries.into_iter().flatten();
    (
        entries.map(|it| minutes(&it["timeSpentSeconds"])).collect(),
        minutes(&fields["timespent"]),
        minutes(&fields["timeestimate"]),
    )
}

#[test]
fn each_shows_at_once() {
    let mut s = setup();
    s.add(1, link(true, 2));
    s.add(1, web(None, "https://example.com", "Example"));
    s.add(1, log(90, Left::Auto));
    s.add(1, watch(ACCOUNT_ID, true));
    s.add(1, Change::Vote { on: true });
    s.add(1, share("Look"));
    let shows = |s: &Setup, waiting: bool| {
        assert_eq!(s.links("AB-1"), ["blocks AB-2"]);
        assert_eq!(s.links("AB-2"), ["is blocked by AB-1"]);
        let links = s.web();
        let seen = (&*links[0].url, &*links[0].title, links[0].waiting);
        assert_eq!(seen, ("https://example.com", "Example", waiting));
        assert_eq!((links.len(), is_new(links[0].id)), (1, waiting));
        assert_eq!(s.time(), (vec![90], 90, 0));
        let fields = s.shown(1).fields;
        assert_eq!(fields["watches"]["isWatching"], true);
        assert_eq!(fields["watches"]["watchCount"], 1);
        assert_eq!(fields["votes"]["hasVoted"], true);
        assert_eq!(fields["votes"]["votes"], 1);
    };
    shows(&s, true);
    let fields = s.shown(1).fields;
    assert_eq!(fields["timetracking"]["timeSpent"], "1h 30m");
    assert_eq!(fields["progress"]["percent"], 100);
    let other = &s.shown(2).fields["issuelinks"][0]["inwardIssue"];
    assert_eq!(other["fields"]["summary"], "Made-up work item 1");
    assert_eq!(other["fields"]["status"]["id"], "1");
    let words: Vec<String> = s.edits().iter().map(|it| it.change.words()).collect();
    let expected = [
        "New link: blocks AB-2",
        "New web link: Example",
        "Logged time: 1h 30m",
        "New watcher: 70121:sam",
        "Voted for it",
        "Shared with kim",
    ];
    assert_eq!(words, expected);
    s.changed();
    s.send().unwrap();
    s.is_settled();
    shows(&s, false);
    assert!(s.changed().contains("AB-2"));
}

#[test]
fn links_and_direction() {
    for (outward, inward_id, outward_id) in [(true, "1", "2"), (false, "2", "1")] {
        let mut s = setup();
        s.add(1, link(outward, 2));
        s.send().unwrap();
        let body = json!({
            "type": {"id": "10000"},
            "inwardIssue": {"id": inward_id}, "outwardIssue": {"id": outward_id},
        });
        assert_eq!(s.last_body(), body);
        s.is_settled();
        let expected = if outward { "blocks" } else { "is blocked by" };
        assert_eq!(s.links("AB-1"), [format!("{expected} AB-2")]);
        assert_eq!(s.links("AB-2").len(), 1);

        // The same again, from either side, is nothing.
        s.add(1, link(outward, 2));
        s.add(2, link(!outward, 1));
        assert_eq!(s.edits(), vec![]);

        // Removed on the other one, and then someone wants it back after all.
        let id = s.link_id(2);
        s.add(2, unlink(&id, !outward, 1));
        assert_eq!((s.links("AB-1").len(), s.links("AB-2").len()), (0, 0));
        s.add(1, link(outward, 2));
        assert_eq!((s.edits(), s.links("AB-2").len()), (vec![], 1));

        s.add(1, unlink(&id, outward, 2));
        s.send().unwrap();
        s.is_settled();
        assert_eq!(
            s.writes().last().unwrap(),
            &format!("DELETE /rest/api/3/issueLink/{id}")
        );
        assert_eq!((s.links("AB-1").len(), s.links("AB-2").len()), (0, 0));
        // Someone else was first.
        let writes = s.writes().len();
        s.add(1, unlink(&id, outward, 2));
        s.send().unwrap();
        assert_eq!((s.edits(), s.writes().len()), (vec![], writes));
    }
    // One that isn't sent yet is gone at once, from the other side too.
    let mut s = setup();
    s.add(1, link(true, 2));
    let id = s.link_id(2);
    s.add(2, unlink(&id, false, 1));
    assert_eq!((s.edits(), s.links("AB-1").len()), (vec![], 0));
    // A refused one shows nowhere, and the next try takes its place.
    s.add(1, link(true, 2));
    s.fake.trouble(Trouble::Refuse(400, "Not allowed"));
    s.send().unwrap();
    assert_eq!(
        (s.reason(), s.links("AB-2").len()),
        ("Not allowed".into(), 0)
    );
    s.add(2, link(false, 1));
    assert_eq!((s.states(), s.links("AB-1").len()), (vec!["Waiting"], 1));
}

#[test]
fn link_to_a_new_one() {
    let new = || {
        let fields = json!({"summary": "New"});
        Change::Create(NewItem {
            space: json!({"id": "1", "key": "AB"}),
            work_type: json!({"id": "10", "name": "Story"}),
            fields: fields.as_object().unwrap().clone(),
            status: status("1"),
            chosen: false,
        })
    };
    let mut s = setup();
    s.fake.set_defaults(json!({"status": status("1").json}));
    let id = new_id();
    s.add(id, new());
    s.add(1, link(true, id));
    s.add(id, link(true, 2));
    assert_eq!(s.links(&new_key(id)), ["is blocked by AB-1", "blocks AB-2"]);
    assert_eq!(s.edits()[1].change.words(), "New link: blocks Other");
    s.fake.trouble(Trouble::Refuse(400, "No"));
    s.send().unwrap();
    assert_eq!(s.states(), ["Refused", "Waiting", "Waiting"]);
    s.syncer.store.retry_edit(s.edits()[0].id, None).unwrap();
    s.changed();
    s.send().unwrap();
    s.is_settled();
    assert!(s.changed().contains("AB-2"));
    let made = s.fake.made()[0]["key"].as_str().unwrap().to_string();
    assert_eq!(s.links("AB-1"), [format!("blocks {made}")]);
    assert_eq!(s.links("AB-2"), [format!("is blocked by {made}")]);
    assert_eq!(s.links(&made).len(), 2);

    let mut s = setup();
    let id = new_id();
    s.add(id, new());
    s.add(1, link(true, id));
    s.add(id, link(true, 2));
    let create = s.edits()[0].id;
    assert!(s.syncer.store.discard_edit(create).unwrap());
    assert_eq!(
        (s.edits(), s.links("AB-1").len(), s.links("AB-2").len()),
        (vec![], 0, 0)
    );
}

#[test]
fn web_links_once() {
    let mut s = setup();
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "example.com",
        " ",
    ] {
        let result = s
            .syncer
            .store
            .add_edit(1, web(None, bad, "Bad"), Utc::now());
        assert!(matches!(result, Err(EditError::Address)), "{bad}");
    }
    assert_eq!(s.edits(), vec![]);

    let long = format!("https://example.com/{}", "a".repeat(280));
    s.add(1, web(None, &long, ""));
    assert_eq!(s.web()[0].title, long);
    // Twice the same address is one link, with the last title.
    s.add(1, web(None, &format!(" {long} "), "Long"));
    assert_eq!((s.edits().len(), &*s.web()[0].title), (1, "Long"));
    s.fake.trouble(Trouble::LoseAfter);
    let _ = s.send();
    s.send_after(LONG_AGO).unwrap();
    s.is_settled();
    let body = s.last_body();
    let hash = body["globalId"]
        .as_str()
        .unwrap()
        .strip_prefix("jirst:")
        .unwrap();
    assert!(hash.len() == 64 && hash.bytes().all(|it| it.is_ascii_hexdigit()));
    assert_eq!(s.web().len(), 1);
    assert_eq!(
        links::global_id("abc"),
        "jirst:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    s.add(1, web(None, &long, "Long"));
    assert_eq!(s.edits(), vec![]);
    let link = s.web()[0].clone();
    s.add(1, web(None, &long, "Longer"));
    assert_eq!((s.web()[0].id, s.web()[0].waiting), (link.id, true));
    // Another address gets another id, and the rest of the link stays.
    s.add(1, web(Some(link.id), "https://example.com/b", "B"));
    assert_eq!(s.edits().len(), 1);
    s.send().unwrap();
    s.is_settled();
    assert_eq!(
        s.last_body()["globalId"],
        links::global_id("https://example.com/b")
    );
    assert_eq!((s.web()[0].id, &*s.web()[0].title), (link.id, "B"));

    // Someone removes it and wants it back. It never goes away in Jira.
    let link = s.web()[0].clone();
    s.add(1, remove_web(&link));
    assert_eq!(s.web(), []);
    s.add(1, web(None, &link.url, "Back"));
    assert_eq!((s.edits().len(), s.web()[0].id), (1, link.id));
    s.add(1, remove_web(&link));
    s.send().unwrap();
    s.is_settled();
    assert_eq!(s.web(), []);
    // It is gone already.
    s.add(1, remove_web(&link));
    s.send().unwrap();
    assert_eq!(s.edits(), vec![]);
    s.add(1, web(Some(link.id), &link.url, "Gone"));
    s.send().unwrap();
    assert_eq!(s.reason(), "This web link is gone");

    // One that isn't sent yet.
    let mut s = setup();
    s.add(1, web(None, "https://example.com", "A"));
    let id = s.web()[0].id;
    s.add(1, web(Some(id), "https://example.com/2", "Two"));
    assert_eq!((s.edits().len(), &*s.web()[0].title), (1, "Two"));
    s.add(1, remove_web(&s.web()[0].clone()));
    assert_eq!(s.edits(), vec![]);
}

#[test]
fn web_link_keeps_the_rest() {
    let link = json!({
        "id": 5, "self": "x", "globalId": "system=1", "relationship": "mentioned",
        "object": {"url": "https://a.example", "title": "A", "icon": {"title": "I"}},
    });
    assert_eq!(links::changed(link.clone(), "https://a.example", "A"), None);
    let expected = json!({
        "globalId": "system=1", "relationship": "mentioned",
        "object": {"url": "https://b.example", "title": "B", "icon": {"title": "I"}},
    });
    assert_eq!(
        links::changed(link, "https://b.example", "B"),
        Some(expected)
    );
}

#[test]
fn time_once() {
    for trouble in [Trouble::LoseAfter, Trouble::DoAndAnswer(504)] {
        for restart in [false, true] {
            let mut s = setup();
            s.add(1, log(60, Left::Auto));
            s.fake.trouble(trouble);
            let _ = s.send();
            assert_eq!(
                (s.states(), s.edits()[0].may_have_arrived),
                (vec!["Waiting"], true)
            );
            if restart {
                s.restart();
            }
            s.send_after(10).unwrap();
            s.is_settled();
            assert_eq!((s.time(), s.writes().len()), ((vec![60], 60, 0), 1));
        }
    }
    // It didn't arrive, and Jira can still be working on it.
    let mut s = setup();
    s.add(1, log(60, Left::Auto));
    s.fake.trouble(Trouble::LoseBefore);
    let _ = s.send();
    s.send_after(60).unwrap();
    assert_eq!((s.states(), s.writes().len()), (vec!["Waiting"], 1));
    s.send_after(130).unwrap();
    s.is_settled();
    assert_eq!(s.writes().len(), 2);
    // A slow Jira does it within the two minutes.
    let mut s = setup();
    s.add(1, log(60, Left::Auto));
    s.fake.trouble(Trouble::LoseBefore);
    let _ = s.send();
    s.fake.do_last_write();
    // Its version comes in first, and shows once.
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(s.time(), (vec![60], 60, 0));
    s.send_after(130).unwrap();
    s.is_settled();
    assert_eq!((s.time().0, s.writes().len()), (vec![60], 1));
    // With a dead token, nothing is there.
    let mut s = setup();
    s.add(1, log(60, Left::Auto));
    s.fake.trouble(Trouble::LoseAfter);
    let _ = s.send();
    s.fake.answer_as_anonymous(true);
    assert!(is_sign_in(s.send_after(200)));
    s.fake.answer_as_anonymous(false);
    s.send_after(400).unwrap();
    assert_eq!((s.time().0, s.writes().len()), (vec![60], 1));
}

#[test]
fn time_that_is_left() {
    for (left, query, expected) in [
        (Left::Auto, "adjustEstimate=auto", 210),
        (Left::Keep, "adjustEstimate=leave", 300),
        (Left::Set(5400), "adjustEstimate=new newEstimate=90m", 90),
    ] {
        let mut s = setup();
        s.fake.set_field(1, "timeestimate", json!(300 * 60));
        s.syncer.fetch_changes(Utc::now()).unwrap();
        s.fake.forget_requests();
        s.add(
            1,
            Change::LogTime(TimeEntry {
                seconds: 5430,
                ..entry(0, None, left)
            }),
        );
        assert_eq!(s.time(), (vec![90], 90, expected));
        s.send().unwrap();
        s.is_settled();
        let line = format!("POST /rest/api/3/issue/1/worklog {query}");
        assert!(s.fake.requests().contains(&line), "{line}");
        let body = s.last_body();
        assert_eq!(body["timeSpentSeconds"], 5400);
        assert_eq!(body["started"], "2026-12-24T09:00:00.000+0100");
        assert_eq!(body["properties"][0]["key"], "jirst.edit");
    }
}

#[test]
fn changed_and_removed_time() {
    let mut s = setup();
    s.fake.set_field(1, "timeestimate", json!(300 * 60));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    // Before it is sent, it is one entry.
    s.add(1, Change::LogTime(entry(30, Some("Note"), Left::Auto)));
    s.edit_time(0, entry(60, Some("Note"), Left::Auto));
    assert_eq!((s.edits().len(), s.time()), (1, (vec![60], 60, 240)));
    s.send().unwrap();
    s.is_settled();

    let writes = s.writes().len();
    s.edit_time(0, entry(60, Some("Note"), Left::Auto));
    assert_eq!(s.edits(), vec![]);
    // Without a note, and two changes in one.
    s.edit_time(0, entry(120, Some("Note"), Left::Auto));
    s.edit_time(0, entry(90, None, Left::Auto));
    assert_eq!((s.edits().len(), s.time()), (1, (vec![90], 90, 210)));
    s.send().unwrap();
    s.is_settled();
    assert_eq!(s.writes().len(), writes + 1);
    assert_eq!(s.last_body()["comment"]["content"], json!([]));
    assert_eq!(s.entry(0).1["comment"]["content"], json!([]));

    // Only what is left.
    s.edit_time(0, entry(90, None, Left::Set(600)));
    s.edit_time(0, entry(100, None, Left::Auto));
    assert_eq!((s.edits().len(), s.time()), (2, (vec![100], 100, 0)));
    s.send().unwrap();
    s.is_settled();

    // Someone else changed it.
    s.edit_time(0, entry(10, None, Left::Auto));
    let mut entries = s.fake.get_item(1)["fields"]["worklog"].clone();
    entries["worklogs"][0]["timeSpentSeconds"] = json!(7200);
    s.fake.set_field(1, "worklog", entries);
    s.send().unwrap();
    assert_eq!(s.states(), ["Conflict"]);
    s.syncer.store.retry_edit(s.edits()[0].id, None).unwrap();
    s.send().unwrap();
    assert_eq!((s.edits(), s.time().0), (vec![], vec![10]));

    s.remove_time(0, Left::Auto);
    assert_eq!(s.time().0, Vec::<i64>::new());
    s.fake.trouble(Trouble::LoseAfter);
    let _ = s.send();
    s.send_after(LONG_AGO).unwrap();
    s.is_settled();
    assert_eq!(s.time().0, Vec::<i64>::new());
}

#[test]
fn restricted_time_stays_restricted() {
    let mut s = setup();
    let who = json!({"type": "role", "value": "Admins", "identifier": "7"});
    let mut old = entry(60, None, Left::Auto).json();
    (old["id"], old["visibility"]) = (json!("9"), who);
    s.fake
        .set_field(1, "worklog", json!({"worklogs": [old], "total": 1}));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.edit_time(0, entry(30, None, Left::Keep));
    s.send().unwrap();
    assert_eq!(
        s.last_body()["visibility"],
        json!({"type": "role", "identifier": "7"})
    );
}

#[test]
fn time_goes_in_order() {
    let mut s = setup();
    s.fake.set_field(1, "timeestimate", json!(480 * 60));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.add(1, left_to(480, 300));
    s.add(1, log(60, Left::Auto));
    s.add(1, left_to(240, 360));
    // The last one isn't part of the first, or the logged hour would come off it.
    assert_eq!((s.edits().len(), s.time().2), (3, 360));
    s.fake.trouble(Trouble::DoAndAnswer(503));
    let _ = s.send();
    assert_eq!((s.writes().len(), s.edits().len()), (1, 3));
    s.send_after(10).unwrap();
    s.is_settled();
    assert_eq!(s.time(), (vec![60], 60, 360));
}

#[test]
fn people() {
    let mut s = setup();
    s.add(1, watch("kim", true));
    s.add(1, watch(ACCOUNT_ID, true));
    s.add(1, watch(ACCOUNT_ID, false));
    s.add(1, watch(ACCOUNT_ID, true));
    assert_eq!(s.shown(1).fields["watches"]["watchCount"], 2);
    s.send().unwrap();
    s.is_settled();
    assert_eq!(s.writes().len(), 2);
    assert_eq!(s.last_body(), ACCOUNT_ID);
    assert_eq!(
        s.shown(1).fields["watches"],
        s.fake.get_item(1)["fields"]["watches"]
    );
    // Changing your mind about someone else leaves it as it was.
    let count = |s: &Setup| s.shown(1).fields["watches"]["watchCount"].clone();
    for (id, on) in [("kim", false), ("lee", true)] {
        s.add(1, watch(id, on));
        assert_eq!(count(&s), if on { 3 } else { 1 });
        s.add(1, watch(id, !on));
        assert_eq!((count(&s), s.edits().len()), (json!(2), 0));
    }
    s.add(1, watch("kim", false));
    s.add(1, Change::Vote { on: true });
    s.send().unwrap();
    s.is_settled();
    let fields = s.shown(1).fields;
    assert_eq!(
        fields["watches"],
        json!({"watchCount": 1, "isWatching": true})
    );
    assert_eq!(fields["votes"], json!({"votes": 1, "hasVoted": true}));
    s.add(1, Change::Vote { on: false });
    assert_eq!(s.shown(1).fields["votes"]["votes"], 0);
    s.send().unwrap();
    s.is_settled();
}

#[test]
fn share_is_never_sent_twice() {
    for trouble in [
        Trouble::LoseAfter,
        Trouble::LoseBefore,
        Trouble::DoAndAnswer(504),
    ] {
        let mut s = setup();
        s.add(1, share("Look"));
        s.fake.trouble(trouble);
        let _ = s.send();
        s.restart();
        s.send_after(LONG_AGO).unwrap();
        assert_eq!((s.states(), s.writes().len()), (vec!["Unsure"], 1));
        // Only the person can.
        let id = s.edits()[0].id;
        s.syncer.store.retry_edit(id, None).unwrap();
        s.send().unwrap();
        assert_eq!((s.edits(), s.writes().len()), (vec![], 2));
    }
    // Never connected, so it can go again by itself.
    let mut s = setup();
    s.add(1, share("Look"));
    let client = std::mem::replace(&mut s.syncer.client, without_dns());
    let _ = s.send();
    assert_eq!(s.states(), ["Waiting"]);
    s.syncer.client = client;
    s.send_after(LONG_AGO).unwrap();
    assert_eq!((s.edits(), s.writes().len()), (vec![], 1));
}

#[test]
fn share_is_plain() {
    let mut s = setup();
    s.add(1, share("<b>Look</b>"));
    s.send().unwrap();
    let users = json!([{"accountId": "kim"}]);
    let body = json!({"to": {"users": users}, "textBody": "<b>Look</b>"});
    assert_eq!(s.last_body(), body);
    s.add(1, share(" "));
    s.send().unwrap();
    assert_eq!(s.last_body(), json!({"to": {"users": users}}));
}

#[test]
fn all_time_entries() {
    let mut s = setup();
    let entries: Vec<Value> = (1..=45)
        .map(|id| {
            let mut one = entry(id, None, Left::Auto).json();
            one["id"] = json!(id.to_string());
            one
        })
        .collect();
    let all = json!({"worklogs": entries, "total": 45});
    s.fake.set_field(1, "worklog", all.clone());
    s.syncer.fetch_changes(Utc::now()).unwrap();
    assert_eq!(s.time().0, (1..=45).collect::<Vec<i64>>());

    // An older Jirst stored only the first ones.
    let mut item = s.syncer.store.work_item_in_jira(1).unwrap().unwrap();
    item.fields["worklog"] = json!({"worklogs": entries[..20], "total": 45});
    s.syncer.store.save_work_items(&[item]).unwrap();
    s.syncer
        .store
        .set_setting("sync.incomplete", "[1]")
        .unwrap();
    s.syncer.compare_ids().unwrap();
    assert_eq!(s.time().0.len(), 45);
    let left = s.syncer.store.setting("sync.incomplete").unwrap();
    assert_eq!(left.as_deref(), Some("[]"));
}

#[test]
fn answers_are_stored() {
    let mut s = setup();
    let ask = Ask::new(s.fake.client(), &account()).leaving(s.syncer.forms.learned.clone(), None);
    s.add(1, web(None, "https://example.com", "A"));
    s.add(1, watch("kim", true));
    s.send().unwrap();
    // Someone else adds one.
    let mut item = s.fake.get_item(1);
    let other = json!({"id": 1, "object": {"url": "https://b.example", "title": "B"}});
    item["remotelink"].as_array_mut().unwrap().push(other);
    s.fake.put_item(item);
    assert_eq!(ask.web_links(1).unwrap().len(), 2);
    assert_eq!(s.web().len(), 1);
    s.syncer.keep_learned().unwrap();
    assert_eq!(s.web().len(), 2);

    assert_eq!(ask.watchers(1).unwrap(), [person("kim").unwrap()]);
    assert_eq!(ask.voters(1).unwrap(), []);
    assert_eq!(ask.web_links(new_id()), Err(ApiError::Offline));
    s.fake.answer_as_anonymous(true);
    assert_eq!(ask.watchers(1), Err(ApiError::SignIn));
    s.fake.answer_as_anonymous(false);

    let path = "/rest/api/3/mypreferences";
    assert_eq!(ask.setting("user.autowatch.disabled"), Ok(None));
    s.fake.set_answer(path, 200, json!(false));
    assert_eq!(
        ask.setting("user.autowatch.disabled"),
        Ok(Some("false".into()))
    );
    ask.set_setting("user.autowatch.disabled", "true").unwrap();
    assert_eq!(s.last_body(), json!(true));
    let last = s.fake.requests().pop().unwrap();
    assert_eq!(last, format!("PUT {path} key=user.autowatch.disabled"));

    // They go with the work item.
    s.syncer.store.remove_work_items(&[1]).unwrap();
    assert_eq!(s.web(), []);
}

#[test]
fn history_reads() {
    let change = |items: Value| {
        json!({
            "created": "2026-12-24T10:00:00.000+0100", "items": items,
            "author": {"accountId": "kim", "displayName": "Kim"},
        })
    };
    let mut s = setup();
    let field = |id: &str, name: &str| Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({}),
    };
    let fields = [
        field("status", "Status today"),
        field("customfield_1", "Size"),
    ];
    s.syncer
        .store
        .replace_references(RefKind::Field, &fields)
        .unwrap();
    // As the test site gives them.
    let one = change(json!([
        {"field": "status", "fieldId": "status", "from": "1", "fromString": "To Do", "to": "4", "toString": "Done"},
        {"field": "assignee", "fieldId": "assignee", "from": "sam", "fromString": "Sam", "to": null, "toString": null},
        {"field": "labels", "fieldId": "labels", "from": null, "fromString": "", "to": null, "toString": "a b"},
        {"field": "description", "fieldId": "description", "from": null, "fromString": null, "to": null, "toString": "Hello"},
        {"field": "duedate", "fieldId": "duedate", "from": "2026-12-31", "fromString": "31/dec/26", "to": "2027-01-02", "toString": "2027-01-02 00:00:00.0"},
        {"field": "Link", "from": null, "fromString": null, "to": "AB-2", "toString": "This work item blocks AB-2"},
        {"field": "Sub-task", "fieldId": "subtask", "from": null, "fromString": null, "to": "7", "toString": "AB-7"},
        {"field": "Key", "from": null, "fromString": "CD-1", "to": null, "toString": "AB-1"},
        {"field": "Old size", "fieldId": "customfield_1", "from": null, "fromString": null, "to": null, "toString": "5"},
        {"field": "Gone", "fieldId": "customfield_2", "from": null, "fromString": "x", "to": null, "toString": null},
    ]));
    let mut item = s.fake.get_item(1);
    let mut many = vec![one];
    let label = json!([{"field": "labels", "fieldId": "labels", "toString": "a"}]);
    many.extend((1..1200).map(|_| change(label.clone())));
    item["changelog"] = json!(many);
    s.fake.put_item(item);
    assert_eq!(s.syncer.store.history(1).unwrap(), None);
    assert_eq!(s.syncer.store.history_at(1).unwrap(), None);
    let ask = Ask::new(s.fake.client(), &account()).leaving(s.syncer.forms.learned.clone(), None);
    s.fake.forget_requests();
    assert_eq!(ask.history(1).unwrap().len(), 1209);
    assert_eq!(s.fake.requests().len(), 12);
    s.syncer.keep_learned().unwrap();
    let events = s.syncer.store.history(1).unwrap().unwrap();
    assert_eq!(events.len(), 1209);
    assert!(s.syncer.store.history_at(1).unwrap().is_some());
    let lines: Vec<String> = events[..10]
        .iter()
        .map(|it| {
            let text = |text: &Option<String>| text.clone().unwrap_or("-".into());
            format!(
                "{} {}: {} > {}",
                it.by.name,
                it.name,
                text(&it.from),
                text(&it.to)
            )
        })
        .collect();
    let expected = [
        "Kim Status today: To Do > Done",
        "Kim assignee: Sam > -",
        "Kim labels: - > a b",
        "Kim description: - > Hello",
        "Kim duedate: 2026-12-31 > 2027-01-02",
        "Kim Link: - > This work item blocks AB-2",
        "Kim Sub-task: - > AB-7",
        "Kim Key: CD-1 > AB-1",
        "Kim Size: - > 5",
        "Kim Gone: x > -",
    ];
    assert_eq!(lines, expected);
    assert_eq!(events[0].at.to_rfc3339(), "2026-12-24T09:00:00+00:00");
}

#[test]
fn nothing_of_it_in_debug() {
    let secret = |change: Change| {
        let text = format!("{change:?}");
        assert!(!text.contains("Secret"), "{text}");
    };
    secret(web(None, "https://example.com/Secret", "Secret"));
    secret(Change::LogTime(entry(1, Some("Secret"), Left::Auto)));
    secret(share("Secret"));
    let link = WebLink {
        id: 1,
        url: "Secret".into(),
        title: "Secret".into(),
        waiting: false,
    };
    assert_eq!(format!("{link:?} {:?}", end(2)), "WebLink(1) LinkEnd(2)");
}

#[test]
fn time_left_after_a_lost_connection() {
    let mut s = setup();
    s.fake.set_field(1, "timeestimate", json!(300 * 60));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.add(1, log(60, Left::Auto));
    s.send().unwrap();
    s.edit_time(0, entry(60, None, Left::Set(600)));
    s.fake.trouble(Trouble::LoseBefore);
    let _ = s.send();
    s.send_after(LONG_AGO).unwrap();
    s.is_settled();
    assert_eq!(s.time().2, 10);
}

#[test]
fn removed_and_added_again() {
    let mut s = setup();
    s.add(1, web(None, "https://example.com/x", "X"));
    s.send().unwrap();
    let link = s.web()[0].clone();
    let fail = |s: &mut Setup| {
        s.fake.trouble(Trouble::DoAndAnswer(503));
        let _ = s.send();
    };
    s.add(1, remove_web(&link));
    fail(&mut s);
    s.add(1, web(None, &link.url, "Back"));
    s.send().unwrap();
    s.send_after(LONG_AGO).unwrap();
    s.is_settled();
    assert_eq!((s.web().len(), &*s.web()[0].title), (1, "Back"));

    // The same after it got another address.
    s.add(1, web(Some(s.web()[0].id), "https://example.com/y", "Y"));
    fail(&mut s);
    s.add(1, web(None, &link.url, "X"));
    s.send_after(LONG_AGO).unwrap();
    s.is_settled();
    let titles: Vec<String> = s.web().into_iter().map(|it| it.title).collect();
    assert_eq!(titles, ["Y", "X"]);

    // A new one that gets the address of one that is there.
    s.add(1, web(None, "https://example.com/z", "Z"));
    let new = s.web()[2].id;
    s.add(1, web(Some(new), &link.url, "X again"));
    assert_eq!((s.edits().len(), s.web().len()), (1, 2));
}

#[test]
fn time_left_follows_logged_time() {
    let acts: [fn(&mut Setup); 5] = [
        |s| s.edit_time(0, entry(120, None, Left::Auto)),
        |s| s.remove_time(0, Left::Auto),
        |s| {
            let id = s.edits()[0].id;
            assert!(s.syncer.store.discard_edit(id).unwrap());
        },
        |s| {
            s.fake.trouble(Trouble::Refuse(400, "No"));
        },
        |s| {
            s.fake.trouble(Trouble::Refuse(400, "No"));
            s.syncer.send_at_most = Duration::ZERO;
            s.send().unwrap();
            s.syncer.send_at_most = Duration::from_secs(20);
            let id = s.edits()[0].id;
            s.syncer.store.retry_edit(id, None).unwrap();
        },
    ];
    for (at, act) in acts.into_iter().enumerate() {
        let mut s = setup();
        s.fake.set_field(1, "timeestimate", json!(300 * 60));
        s.syncer.fetch_changes(Utc::now()).unwrap();
        s.add(1, log(60, Left::Auto));
        s.add(1, left_to(240, 360));
        act(&mut s);
        s.send().unwrap();
        assert!(!s.states().contains(&"Conflict"), "{at}");
        assert_eq!(s.time_in_jira().2, 360, "{at}");
    }
    // Someone else's change still is one.
    let mut s = setup();
    s.fake.set_field(1, "timeestimate", json!(300 * 60));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.add(1, log(60, Left::Auto));
    s.add(1, left_to(240, 360));
    s.fake.set_field(1, "timeestimate", json!(100 * 60));
    s.edit_time(0, entry(30, None, Left::Auto));
    s.send().unwrap();
    assert_eq!(s.states(), ["Conflict"]);
}

#[test]
fn old_answer_about_web_links() {
    let mut s = setup();
    let ask = Ask::new(s.fake.client(), &account()).leaving(s.syncer.forms.learned.clone(), None);
    ask.web_links(1).unwrap();
    s.add(1, web(None, "https://example.com", "A"));
    s.send().unwrap();
    s.syncer.keep_learned().unwrap();
    assert_eq!(s.web().len(), 1);
}

#[test]
fn less_than_a_minute() {
    let mut s = setup();
    let short = TimeEntry {
        seconds: 59,
        ..entry(0, None, Left::Auto)
    };
    let result = s
        .syncer
        .store
        .add_edit(1, Change::LogTime(short), Utc::now());
    assert!(matches!(result, Err(EditError::NoTime)));
}

#[test]
fn new_link_gets_a_removed_address() {
    for removed in [true, false] {
        let mut s = setup();
        s.add(1, web(None, "https://example.com/a", "A"));
        s.send().unwrap();
        let link = s.web()[0].clone();
        s.add(1, web(None, "https://example.com/z", "Z"));
        let new = s.web().into_iter().find(|it| it.title == "Z").unwrap().id;
        s.add(
            1,
            match removed {
                true => remove_web(&link),
                false => web(Some(link.id), "https://example.com/b", "B"),
            },
        );
        s.add(1, web(Some(new), &link.url, "New"));
        s.send().unwrap();
        s.is_settled();
        let titles: Vec<String> = s.web().into_iter().map(|it| it.title).collect();
        let expected = if removed { &["New"][..] } else { &["B", "New"] };
        assert_eq!(titles, expected);
    }
}

#[test]
fn time_left_after_theirs() {
    let mut s = setup();
    s.fake.set_field(1, "timeestimate", json!(300 * 60));
    s.syncer.fetch_changes(Utc::now()).unwrap();
    s.add(1, left_to(300, 360));
    s.fake.trouble(Trouble::LoseBefore);
    let _ = s.send();
    s.add(1, left_to(360, 200));
    s.fake.set_field(1, "timeestimate", json!(100 * 60));
    s.send_after(LONG_AGO).unwrap();
    assert_eq!(s.states(), ["Conflict", "Waiting"]);
    let first = s.edits()[0].id;
    s.syncer.store.discard_edit(first).unwrap();
    s.send_after(LONG_AGO).unwrap();
    s.is_settled();
    assert_eq!(s.time().2, 200);
}

/// What the board and the lists know of the other end changes with the link too.
#[test]
fn both_ends_know_the_link() {
    let mut s = setup();
    let links = |s: &Setup, key: &str| {
        let facts = s.syncer.store.facts(key).unwrap().unwrap();
        facts.links().len()
    };
    let before = links(&s, "AB-2");
    s.add(1, link(true, 2));
    assert_eq!(links(&s, "AB-2"), before + 1);
    let edit = s.edits()[0].id;
    s.syncer.store.discard_edit(edit).unwrap();
    assert_eq!(links(&s, "AB-2"), before);
}

/// Jira's answer shows with what waits, before sync stored it.
#[test]
fn waiting_links_over_an_answer() {
    let mut s = setup();
    let there = |id: u64| WebLink {
        id,
        url: format!("https://example.com/{id}"),
        title: format!("Page {id}"),
        waiting: false,
    };
    s.add(1, remove_web(&there(1)));
    s.add(1, web(Some(2), "https://example.com/2", "Renamed"));
    s.add(1, web(None, "https://example.com/new", "New"));
    let answer = [there(1), there(2), there(3)];
    let shown = s.syncer.store.web_links_in(1, &answer).unwrap();
    let shown: Vec<_> = shown.iter().map(|it| (&*it.title, it.waiting)).collect();
    assert_eq!(shown, [("Renamed", true), ("Page 3", false), ("New", true)]);
}

/// What someone chose for the time that is left stays when they change an entry that waits.
#[test]
fn chosen_time_left_stays() {
    for (left, expected) in [
        (Left::Auto, Left::Auto),
        (Left::Keep, Left::Keep),
        (Left::Set(18000), Left::Set(16200)),
    ] {
        let mut s = setup();
        s.add(1, log(60, left));
        let (id, from) = s.entry(0);
        let to = entry(90, None, Left::Auto);
        s.add(1, Change::EditTime { id, from, to });
        let edits = s.syncer.store.edits().unwrap();
        let Change::LogTime(entry) = &edits[0].change else {
            panic!()
        };
        assert_eq!((entry.seconds, entry.left), (5400, expected));
    }
}
