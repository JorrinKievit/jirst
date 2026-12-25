//! Making a copy of a work item, on the screen.

use jirst_core::{
    edits::{FileFrom, NewItem},
    forms::May,
};

use super::{
    link::{begin, end, epic, wait},
    remove::{plain, says as is_said, subtask},
    *,
};
use crate::create::tests::{know, new_ones, story};

fn text(words: &str) -> Value {
    json!({"type": "doc", "version": 1, "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": words}]},
    ]})
}

/// A text with pictures that have these names.
fn with_pictures(names: &[&str]) -> Value {
    let picture = |name: &&str| {
        json!({"type": "mediaSingle", "content": [
            {"type": "media", "attrs": {"type": "file", "id": format!("m-{name}"), "alt": name}},
        ]})
    };
    let all: Vec<Value> = names.iter().map(picture).collect();
    json!({"type": "doc", "version": 1, "content": all})
}

fn file(id: &str, name: &str) -> Value {
    json!({"id": id, "filename": name, "size": 10, "mimeType": "image/png",
        "created": "2026-12-01T10:00:00.000+0000"})
}

fn comment(id: &str, words: &str) -> Value {
    json!({"id": id, "author": {"accountId": "kim", "displayName": "Kim"},
        "created": "2026-12-01T10:00:00.000+0000", "body": text(words)})
}

fn begin_clone(app: &mut TestApp, id: u64) {
    with(app, |shell, window, cx| shell.clone_item(id, window, cx));
    wait(app);
}

fn send(app: &mut TestApp) {
    app.click("send-clone");
    wait(app);
}

/// What each edit does, and to which of the new ones, counted from 0.
fn chain(app: &mut TestApp) -> Vec<(usize, String)> {
    let new: Vec<u64> = new_ones(app).into_iter().map(|it| it.0).collect();
    let all = edits(app).into_iter().map(|edit| {
        let at = new.iter().position(|id| *id == edit.item);
        let what = match &edit.change {
            Change::Create(new) => format!("create {}", new.work_type["name"].as_str().unwrap()),
            Change::Link { kind, other, .. } => {
                format!("link {} {}", kind["name"].as_str().unwrap(), other.id)
            }
            Change::AddFile { name, .. } => format!("file {name}"),
            Change::AddComment { body, .. } => format!("comment {body}"),
            Change::WebLink { url, .. } => format!("web {url}"),
            other => format!("{other:?}"),
        };
        (at.unwrap_or(99), what)
    });
    all.collect()
}

fn cloners(app: &mut TestApp) {
    let json = json!({"id": "3", "name": "Cloners", "inward": "is cloned by", "outward": "clones"});
    store(app, |store| {
        let mut all = store.references(RefKind::LinkType).unwrap();
        all.push(Reference {
            kind: RefKind::LinkType,
            id: "3".into(),
            name: "Cloners".into(),
            json,
        });
        store.replace_references(RefKind::LinkType, &all).unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
}

fn full() -> WorkItem {
    let kind = json!({"id": "1", "name": "Blocks", "inward": "is blocked by", "outward": "blocks"});
    let cloned =
        json!({"id": "3", "name": "Cloners", "inward": "is cloned by", "outward": "clones"});
    item(
        1,
        TO_DO,
        json!({
            "status": status(TO_DO).json,
            "labels": ["web"],
            "attachment": [file("70", "plan.pdf")],
            "issuelinks": [
                {"id": "50", "type": kind, "outwardIssue": end(2)},
                {"id": "51", "type": cloned, "outwardIssue": end(3)},
            ],
            "comment": {"comments": [comment("60", "Looks good")]},
        }),
    )
}

#[gpui_kit::test]
fn clone(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1), plain(2)]);
    cloners(&mut app);
    begin_clone(&mut app, 1);
    // It has nothing else.
    assert!(!is_on_screen(&mut app, "clone-parts"));
    let no_link = "The copy isn't linked to AB-1, because this site has no link for clones";
    assert!(!has_label(&mut app, no_link));
    assert!(has_label(&mut app, "Assignee: Unassigned"));
    click_label(&mut app, "Summary, required");
    press(&mut app, "secondary-a");
    type_text(&mut app, "Another one");
    send(&mut app);
    let new: Vec<NewItem> = new_ones(&mut app).into_iter().map(|it| it.1).collect();
    assert_eq!(new[0].fields["summary"], "Another one");
    let expected = [(0, "create Story"), (0, "link Cloners 1")];
    let expected = expected.map(|(at, what)| (at, what.to_string()));
    assert_eq!(chain(&mut app), expected);
}

#[gpui_kit::test]
fn clone_in_order(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![full(), plain(2), plain(3), subtask(11, 1)]);
    cloners(&mut app);
    store(&mut app, |store| {
        let object = json!({"url": "https://example.com", "title": "Example"});
        let link = json!({"id": 9, "object": object});
        store.save_web_links(1, &[link]).unwrap();
    });
    begin_clone(&mut app, 1);
    for name in [
        "Attachments (1)",
        "Sub-tasks (1)",
        "Links (2)",
        "Comments (1)",
    ] {
        click_label(&mut app, name);
    }
    assert!(!has_label(&mut app, "Child items (0)"));
    send(&mut app);
    let all = chain(&mut app);
    let what: Vec<(usize, &str)> = all.iter().map(|(at, it)| (*at, &**it)).collect();
    assert_eq!(what[0], (0, "create Story"));
    assert_eq!(what[1], (0, "link Cloners 1"));
    assert_eq!(what[2], (0, "file plan.pdf"));
    // The link to what it was a clone of stays behind.
    assert_eq!(what[3], (0, "link Blocks 2"));
    assert_eq!(what[4], (0, "web https://example.com"));
    assert!(what[5].1.starts_with("comment") && what[5].1.contains("Kim wrote on"));
    assert_eq!(what[6], (1, "create Sub-task"));
    assert_eq!(what.len(), 7);
    let new = new_ones(&mut app);
    assert_eq!(new[1].1.fields["parent"]["id"], json!(new[0].0.to_string()));
    assert_eq!(new[0].1.fields["summary"], "CLONE - Work item 1");
    assert_eq!(new[1].1.fields["summary"], "Work item 11");
    // The first of them waits for nobody, and all others for it.
    let edits = edits(&mut app);
    let first = edits[0].id;
    assert!(edits[1..].iter().all(|it| it.after.contains(&first)));
}

#[gpui_kit::test]
fn a_refused_part(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![full(), plain(2), plain(3)]);
    cloners(&mut app);
    begin_clone(&mut app, 1);
    click_label(&mut app, "Attachments (1)");
    click_label(&mut app, "Comments (1)");
    send(&mut app);
    let all = edits(&mut app);
    let is_file = |edit: &&Edit| matches!(edit.change, Change::AddFile { .. });
    let file = all.iter().find(is_file).unwrap().id;
    let reason = "Too large".to_string();
    set(&mut app, file, EditState::Refused { reason }, false, None);
    app.click("close-note");
    pending(&mut app);
    assert!(is_said(&mut app, "plan.pdf"));
    let now = edits(&mut app);
    assert_eq!(now.len(), all.len());
    let refused = |edit: &&Edit| matches!(edit.state, EditState::Refused { .. });
    assert_eq!(now.iter().filter(refused).count(), 1);
    // The others don't wait for it, so they go.
    assert!(now.iter().all(|edit| !edit.after.contains(&file)));
}

#[gpui_kit::test]
fn children_of_an_epic(cx: &mut TestAppContext) {
    let above = json!({"id": "1", "key": "AB-1"});
    let child = item(2, TO_DO, json!({"parent": above}));
    let mut app = begin(cx, vec![epic(1, json!({})), child]);
    begin_clone(&mut app, 1);
    click_label(&mut app, "Child items (1)");
    send(&mut app);
    let new = new_ones(&mut app);
    assert_eq!(new.len(), 2);
    assert_eq!(new[1].1.fields["parent"]["id"], json!(new[0].0.to_string()));
}

/// Two pictures in the description, of which one has a name that two files have.
fn pictures(cx: &mut TestAppContext) -> TestApp<'_> {
    let files = [
        file("70", "one.png"),
        file("71", "two.png"),
        file("72", "two.png"),
    ];
    let fields = json!({"status": status(TO_DO).json, "attachment": files,
        "description": with_pictures(&["one.png", "two.png"])});
    begin(cx, vec![item(1, TO_DO, fields)])
}

/// The files of Jira that go along, by id.
fn files(app: &mut TestApp) -> Vec<String> {
    let all = edits(app).into_iter().filter_map(|edit| match edit.change {
        Change::AddFile {
            from: FileFrom::Jira { attachment },
            ..
        } => Some(attachment),
        _ => None,
    });
    all.collect()
}

#[gpui_kit::test]
fn pictures_in_a_clone(cx: &mut TestAppContext) {
    let mut app = pictures(cx);
    let fake = Fake {
        pictures: Mutex::new(Some(vec!["70".into(), "72".into()])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    begin_clone(&mut app, 1);
    // Also without the box, and in the box they don't go twice.
    send(&mut app);
    assert_eq!(files(&mut app), ["70", "72"]);
}

#[gpui_kit::test]
fn no_file_goes_twice(cx: &mut TestAppContext) {
    let mut app = pictures(cx);
    let fake = Fake {
        pictures: Mutex::new(Some(vec!["70".into(), "72".into()])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    begin_clone(&mut app, 1);
    click_label(&mut app, "Attachments (3)");
    send(&mut app);
    let mut all = files(&mut app);
    all.sort();
    assert_eq!(all, ["70", "71", "72"]);
}

#[gpui_kit::test]
fn pictures_offline(cx: &mut TestAppContext) {
    let mut app = pictures(cx);
    begin_clone(&mut app, 1);
    let line = "1 picture only comes along with a connection";
    assert!(has_label(&mut app, line));
    send(&mut app);
    assert_eq!(files(&mut app), ["70"]);
}

#[gpui_kit::test]
fn comments_in_a_clone(cx: &mut TestAppContext) {
    let mut secret = comment("61", "For admins");
    secret["visibility"] = json!({"type": "role", "value": "Administrators"});
    let mut note = comment("62", "Internal");
    note["jsdPublic"] = json!(false);
    let all = json!({"comments": [comment("60", "Looks good"), secret, note]});
    let fields = json!({"status": status(TO_DO).json, "comment": all});
    let mut app = begin(cx, vec![item(1, TO_DO, fields)]);
    begin_clone(&mut app, 1);
    let line = "2 comments stay behind, because not everyone can see them";
    assert!(!has_label(&mut app, line));
    click_label(&mut app, "Comments (1)");
    assert!(has_label(&mut app, line));
    send(&mut app);
    let all = chain(&mut app);
    let comments: Vec<_> = all
        .iter()
        .filter(|it| it.1.starts_with("comment"))
        .collect();
    assert_eq!(comments.len(), 1);
    assert!(comments[0].1.contains("Kim wrote on") && comments[0].1.contains("Looks good"));
}

/// Jira gives a copy no request type, so no customer reads what comes with it.
#[gpui_kit::test]
fn clone_a_request(cx: &mut TestAppContext) {
    let mut note = comment("62", "Internal");
    note["jsdPublic"] = json!(false);
    let all = json!({"comments": [comment("60", "Looks good"), note]});
    let fields = json!({"status": status(TO_DO).json, "comment": all,
        super::REQUEST: {"requestType": {"id": "1"}}});
    let mut app = begin(cx, vec![item(1, TO_DO, fields)]);
    super::service_space(&mut app);
    begin_clone(&mut app, 1);
    click_label(&mut app, "Comments (1)");
    send(&mut app);
    let all = edits(&mut app);
    let comments = all.iter().filter_map(|it| match &it.change {
        Change::AddComment { to_customer, .. } => Some(*to_customer),
        Change::AddNote { .. } => panic!("a note needs a request"),
        _ => None,
    });
    assert_eq!(comments.collect::<Vec<_>>(), [false]);
}

#[gpui_kit::test]
fn clone_what_fits(cx: &mut TestAppContext) {
    let boat = json!({"status": status(TO_DO).json, "customfield_30": "Red"});
    let mut app = begin(cx, vec![item(1, TO_DO, boat)]);
    let fake = Fake {
        edit_form: Mutex::new(Some(vec![field(
            "customfield_30",
            "Boat",
            false,
            FieldKind::Text,
        )])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    begin_clone(&mut app, 1);
    let line = "These can't be filled in on a new work item, so they stay behind: Boat";
    assert!(has_label(&mut app, line));
}

#[gpui_kit::test]
fn clone_without_a_form(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    store(&mut app, |store| {
        let may = May::everything();
        store
            .save_space("1", &[], &vec![], &may, Utc::now())
            .unwrap();
    });
    begin_clone(&mut app, 1);
    let text = "Jirst doesn't know the fields of this space yet, and there's no connection";
    assert!(has_label(&mut app, text));
    assert!(!is_on_screen(&mut app, "send-clone"));
}

#[gpui_kit::test]
fn clone_without_a_link(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    begin_clone(&mut app, 1);
    let line = "The copy isn't linked to AB-1, because this site has no link for clones";
    assert!(has_label(&mut app, line));
}

#[gpui_kit::test]
fn typed_description_stays(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![plain(1)]);
    store(&mut app, |store| {
        let mut fields = story();
        let mut fields_of = fields.iter_mut();
        let description = fields_of.find(|it| it.id == "description").unwrap();
        description.required = true;
        know(store, "1", fields, &May::everything());
    });
    begin_clone(&mut app, 1);
    app.click("edit-description");
    type_text(&mut app, "Typed here");
    send(&mut app);
    let new = new_ones(&mut app).remove(0).1;
    assert!(new.fields["description"].to_string().contains("Typed here"));
}

#[gpui_kit::test]
fn file_that_arrives_meanwhile(cx: &mut TestAppContext) {
    let with = |id: &str| {
        let files = json!([file(id, "plan.pdf")]);
        let now = status(TO_DO).json;
        item(1, TO_DO, json!({"status": now, "attachment": files}))
    };
    let mut app = begin(cx, vec![with("edit-99")]);
    begin_clone(&mut app, 1);
    click_label(&mut app, "Attachments (1)");
    // Not there yet, and not on this computer any more.
    send(&mut app);
    assert!(is_said(&mut app, "plan.pdf is on its way to Jira"));
    assert!(edits(&mut app).is_empty());
    store(&mut app, |store| {
        store.save_work_items(&[with("70")]).unwrap()
    });
    send(&mut app);
    assert_eq!(files(&mut app), ["70"]);
}

#[gpui_kit::test]
fn below_what_doesnt_fit(cx: &mut TestAppContext) {
    let mut below = subtask(11, 1);
    below.fields["customfield_30"] = json!("Red");
    let mut app = begin(cx, vec![plain(1), below]);
    store(&mut app, |store| {
        let named = |id: &str| Named {
            id: id.into(),
            name: "".into(),
        };
        let summary = || field("summary", "Summary", true, FieldKind::Text);
        let effort = field("customfield_7", "Effort", true, FieldKind::Number);
        let forms = vec![
            (named("11"), vec![summary()]),
            (named("13"), vec![summary(), effort]),
        ];
        let kinds = forms.iter().map(|it| (it.0.clone(), vec![status(TO_DO)]));
        let kinds: Vec<_> = kinds.collect();
        let may = May::everything();
        store
            .save_space("1", &forms, &kinds, &may, Utc::now())
            .unwrap();
    });
    let boat = field("customfield_30", "Boat", false, FieldKind::Text);
    let fake = Fake {
        edit_form: Mutex::new(Some(vec![boat])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    begin_clone(&mut app, 1);
    let lost = "These can't be filled in on a new work item, so they stay behind: Boat";
    let empty = "Jira can refuse the copy of AB-11, because this is empty: Effort";
    assert!(!has_label(&mut app, lost) && !has_label(&mut app, empty));
    click_label(&mut app, "Sub-tasks (1)");
    assert!(has_label(&mut app, lost) && has_label(&mut app, empty));
}

#[gpui_kit::test]
fn asks_again_after_offline(cx: &mut TestAppContext) {
    let mut app = pictures(cx);
    begin_clone(&mut app, 1);
    let line = "1 picture only comes along with a connection";
    assert!(has_label(&mut app, line));
    let fake = Fake {
        pictures: Mutex::new(Some(vec!["70".into(), "72".into()])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    click_label(&mut app, "Attachments (3)");
    wait(&mut app);
    assert!(!has_label(&mut app, line));
}

#[gpui_kit::test]
fn pictures_in_comments(cx: &mut TestAppContext) {
    let mut one = comment("60", "");
    one["body"] = with_pictures(&["one.png"]);
    let fields = json!({"status": status(TO_DO).json, "attachment": [file("70", "one.png")],
        "comment": {"comments": [one]}});
    let mut app = begin(cx, vec![item(1, TO_DO, fields)]);
    begin_clone(&mut app, 1);
    click_label(&mut app, "Comments (1)");
    send(&mut app);
    assert_eq!(files(&mut app), ["70"]);
    let all = edits(&mut app).into_iter();
    let mut marks = all.filter_map(|edit| match edit.change {
        Change::AddFile { mark, .. } => mark,
        _ => None,
    });
    let mark = marks.next().unwrap();
    let all = chain(&mut app);
    let said = all.iter().find(|it| it.1.starts_with("comment")).unwrap();
    assert!(said.1.contains(&mark));
}

#[gpui_kit::test]
fn text_that_changes_meanwhile(cx: &mut TestAppContext) {
    let with = |name: &str| {
        let files = [
            file("70", "image.png"),
            file("71", "image.png"),
            file("72", "diagram.png"),
        ];
        let now = status(TO_DO).json;
        let text = with_pictures(&[name]);
        let fields = json!({"status": now, "attachment": files, "description": text});
        item(1, TO_DO, fields)
    };
    let mut app = begin(cx, vec![with("image.png")]);
    let fake = Fake {
        pictures: Mutex::new(Some(vec!["70".into()])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    begin_clone(&mut app, 1);
    store(&mut app, |store| {
        let now = [with("diagram.png")];
        store.save_work_items(&now).unwrap()
    });
    send(&mut app);
    assert_eq!(files(&mut app), ["72"]);
}
