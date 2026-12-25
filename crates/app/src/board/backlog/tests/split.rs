//! Splitting a work item, from its row in the backlog.

use jirst_core::{
    edits::{Change, Edit, EditState, Place},
    forms::May,
    sync::SyncEvent,
};

use super::*;
use crate::edit::tests::{edits, with};

const NAME: &str = "Split work item";

fn kind(id: &str, name: &str, inward: &str, outward: &str) -> Reference {
    Reference {
        kind: RefKind::LinkType,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "inward": inward, "outward": outward}),
    }
}

/// Jirst knows the form, with an estimate and a sprint, and the kinds of links.
fn ready(app: &mut TestApp) {
    store(app, |store| {
        let mut form = story();
        form.push(field(POINTS, "Story points", false, FieldKind::Number));
        form.push(field(SPRINT, "Sprint", false, FieldKind::Sprint));
        know_forms(store, "1", form, &May::everything());
        let kinds = [
            kind("1", "Blocks", "is blocked by", "blocks"),
            kind("2", "Relates", "relates to", "relates to"),
        ];
        store.replace_references(RefKind::LinkType, &kinds).unwrap();
    });
    let large = gpui_kit::size(px(1300.), px(1500.));
    app.cx.simulate_window_resize(app.handle, large);
    app.settle();
}

fn wait(app: &mut TestApp) {
    app.window(|_, _| {});
    app.wait(std::time::Duration::from_millis(300));
    app.window(|_, _| {});
}

fn split(app: &mut TestApp, id: u64) {
    with(app, |shell, window, cx| shell.split_item(id, window, cx));
    wait(app);
}

fn send(app: &mut TestApp) {
    app.click("send-split");
    wait(app);
}

fn write(app: &mut TestApp, label: &str, text: &str) {
    click_label(app, label);
    press(app, "secondary-a");
    type_text(app, text);
}

fn can(app: &mut TestApp, id: u64) -> bool {
    with(app, |shell, _, cx| {
        shell.actions(id, cx).iter().any(|it| it.name == NAME)
    })
}

fn new_fields(app: &mut TestApp) -> Vec<serde_json::Map<String, Value>> {
    new_ones(app).into_iter().map(|it| it.1.fields).collect()
}

fn choose(app: &mut TestApp, list: &str, name: &str) {
    crate::create::tests::choose(app, list, name);
    wait(app);
}

#[gpui_kit::test]
fn opens_from_the_backlog(cx: &mut TestAppContext) {
    let mut below = subtask(2, 1, TO_DO);
    below.fields["issuetype"]["subtask"] = json!(true);
    let mut app = open_with(cx, scrum(), vec![item(1, TO_DO, json!({})), below]);
    ready(&mut app);
    assert!(can(&mut app, 1));
    assert!(!can(&mut app, 2));
    app.click("tab-board");
    assert!(!can(&mut app, 1));
    app.click("tab-backlog");
    for kind in ["business", "service_desk"] {
        store(&mut app, |store| {
            let mut other = space("1", "AB", "Alpha");
            other.json["projectTypeKey"] = json!(kind);
            store.save_references(&[other]).unwrap();
        });
        news(&mut app, SyncEvent::ReferencesChanged);
        assert!(!can(&mut app, 1), "{kind}");
    }
}

#[gpui_kit::test]
fn fields(cx: &mut TestAppContext) {
    let mut app = open(cx);
    ready(&mut app);
    split(&mut app, 3);
    assert!(is_on_screen(&mut app, "split-fields"));
    assert!(has_label(&mut app, "Summary of AB-3, required"));
    assert!(has_label(&mut app, "Estimate of AB-3"));
    assert!(!has_label(&mut app, "Remove new work item 1"));
    // Without a summary there is nothing to make.
    send(&mut app);
    assert!(edits(&mut app).is_empty());
    let wrong = "Summary of new work item 1, required. Fill this in";
    assert!(has_label(&mut app, wrong));
    // The new one has the keyboard, and Enter makes room for the next.
    type_text(&mut app, "One");
    press(&mut app, "enter");
    type_text(&mut app, "Two");
    press(&mut app, "enter");
    // An empty one doesn't make another.
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Summary of new work item 3, required"));
    assert!(!has_label(&mut app, "Summary of new work item 4, required"));
    app.click("add-another");
    type_text(&mut app, "Four");
    click_label(&mut app, "Remove new work item 2");
    // An estimate without a summary isn't lost without a word.
    write(&mut app, "Estimate of new work item 3", "2");
    send(&mut app);
    assert!(edits(&mut app).is_empty());
    write(&mut app, "Estimate of new work item 3", "");
    press(&mut app, "backspace");
    press(&mut app, "secondary-enter");
    wait(&mut app);
    let made: Vec<Value> = new_fields(&mut app)
        .iter()
        .map(|it| it["summary"].clone())
        .collect();
    assert_eq!(made, ["One", "Four"]);
    assert!(!is_on_screen(&mut app, "split-fields"));
}

/// Whether a field is where someone can see it.
fn in_view(app: &mut TestApp, label: &str) -> bool {
    app.window(|window, _| {
        let view = window.find("split-fields").bounds();
        let field = window.find_by_label(label).bounds();
        field.top() >= view.top() && field.bottom() <= view.bottom()
    })
}

#[gpui_kit::test]
fn many_lines(cx: &mut TestAppContext) {
    let mut app = open(cx);
    ready(&mut app);
    store(&mut app, |store| {
        let mut form = story();
        form.push(field("customfield_31", "Boat", true, FieldKind::Text));
        know_forms(store, "1", form, &May::everything());
    });
    let low = gpui_kit::size(px(1200.), px(600.));
    app.cx.simulate_window_resize(app.handle, low);
    app.settle();
    split(&mut app, 3);
    // The first one stays without a summary.
    write(&mut app, "Estimate of new work item 1", "1");
    for _ in 0..12 {
        press(&mut app, "enter");
        type_text(&mut app, "More");
    }
    app.window(|_, _| {});
    assert!(in_view(&mut app, "Summary of new work item 13, required"));
    assert!(!in_view(&mut app, "Summary of new work item 1, required"));
    press(&mut app, "secondary-enter");
    app.window(|_, _| {});
    let wrong = "Summary of new work item 1, required. Fill this in";
    assert!(in_view(&mut app, wrong));
    type_text(&mut app, "One");
    press(&mut app, "secondary-enter");
    app.window(|_, _| {});
    assert!(in_view(&mut app, "Boat, required. Fill this in"));
    type_text(&mut app, "Red");
    press(&mut app, "secondary-enter");
    wait(&mut app);
    let new = new_fields(&mut app);
    assert_eq!(new.len(), 13);
    assert!(new.iter().all(|it| it["customfield_31"] == "Red"));
}

#[gpui_kit::test]
fn estimates(cx: &mut TestAppContext) {
    let mut app = open(cx);
    ready(&mut app);
    split(&mut app, 6);
    assert!(has_label(&mut app, "Total 6, was 6"));
    type_text(&mut app, "One");
    write(&mut app, "Estimate of new work item 1", "2.5");
    assert!(has_label(&mut app, "Total 8.5, was 6"));
    write(&mut app, "Estimate of AB-6", "3");
    assert!(has_label(&mut app, "Total 5.5, was 6"));
    send(&mut app);
    assert_eq!(new_fields(&mut app)[0][POINTS], json!(2.5));
    let own = |edit: &Edit| {
        edit.item == 6
            && matches!(&edit.change, Change::Estimate { board, from: Some(6.), to: Some(3.), .. }
                if board == "10")
    };
    let all = edits(&mut app);
    assert!(all.iter().any(own));
    // It is one on its own.
    let own = all.iter().find(|it| own(it)).unwrap();
    assert!(own.after.is_empty());
}

#[gpui_kit::test]
fn no_estimate(cx: &mut TestAppContext) {
    let mut app = open_with(cx, scrum(), vec![item(1, TO_DO, json!({}))]);
    ready(&mut app);
    store(&mut app, |store| {
        know_forms(store, "1", story(), &May::everything());
    });
    split(&mut app, 1);
    assert!(!has_label(&mut app, "Estimate of AB-1"));
    assert!(!is_on_screen(&mut app, "sum"));
}

#[gpui_kit::test]
fn where_to(cx: &mut TestAppContext) {
    let mut app = open(cx);
    ready(&mut app);
    // In the backlog there is nothing to choose.
    split(&mut app, 3);
    assert!(!has_label(
        &mut app,
        "Where new work item 1 goes, required: Backlog"
    ));
    app.click("cancel");
    wait(&mut app);
    split(&mut app, 1);
    type_text(&mut app, "To the backlog");
    press(&mut app, "enter");
    type_text(&mut app, "Later");
    choose(
        &mut app,
        "Where new work item 2 goes, required: Backlog",
        "Sprint 6",
    );
    // The next one starts with the same choice.
    app.click("add-another");
    type_text(&mut app, "Now");
    choose(
        &mut app,
        "Where new work item 3 goes, required: Sprint 6",
        "Sprint 5",
    );
    send(&mut app);
    let new = new_ones(&mut app);
    let sprints: Vec<_> = new
        .iter()
        .map(|(_, new)| new.fields.get(SPRINT).map(|it| it["id"].clone()))
        .collect();
    assert_eq!(sprints, [None, Some(json!(6)), Some(json!(5))]);
    let ids: Vec<u64> = new.into_iter().map(|it| it.0).collect();
    let shown = format!(
        "Sprint 5: 1 {} 2 | Sprint 6: {} | Backlog: {} 3 4 5 6",
        ids[2], ids[1], ids[0]
    );
    assert_eq!(rows(&mut app), shown);
}

#[gpui_kit::test]
fn on_a_kanban_board(cx: &mut TestAppContext) {
    let kanban = BoardSettings {
        backlog: Backlog::Statuses(vec![TO_DO.to_string()]),
        columns: settings("10").columns[1..].to_vec(),
        ..settings("10")
    };
    let items = (1..=2).map(|id| item(id, TO_DO, json!({})));
    let mut app = open_with(cx, kanban, items.collect());
    ready(&mut app);
    split(&mut app, 1);
    assert!(!has_label(
        &mut app,
        "Where new work item 1 goes, required: Backlog"
    ));
    type_text(&mut app, "One");
    send(&mut app);
    let new = new_ones(&mut app)[0].0;
    assert!(rows(&mut app).contains(&format!("Backlog: 1 {new} 2")));
}

fn with_everything() -> WorkItem {
    let picture = json!({"type": "doc", "version": 1, "content": [
        {"type": "mediaSingle", "content": [
            {"type": "media", "attrs": {"type": "file", "id": "m", "alt": "one.png"}}]},
    ]});
    let relates = json!({"id": "2", "name": "Relates", "inward": "relates to",
        "outward": "relates to"});
    let fields = json!({
        "description": picture,
        "labels": ["web"],
        "customfield_7": 4.0,
        "assignee": person("kim", "Kim")["assignee"],
        "parent": {"id": "9", "key": "AB-9"},
        "comment": {"comments": [{"id": "60", "body": {}}]},
        "worklog": {"worklogs": [{"id": "61"}]},
        "timeestimate": 3600,
        "attachment": [
            {"id": "70", "filename": "one.png", "size": 10},
            {"id": "71", "filename": "plan.pdf", "size": 10},
        ],
        "issuelinks": [{"id": "50", "type": relates, "outwardIssue": {"id": "2", "key": "AB-2"}}],
        POINTS: 8.0,
        SPRINT: within(5),
    });
    item(1, DOING, fields)
}

#[gpui_kit::test]
fn what_goes_along(cx: &mut TestAppContext) {
    let mut app = open_with(
        cx,
        scrum(),
        vec![with_everything(), item(2, TO_DO, json!({}))],
    );
    ready(&mut app);
    split(&mut app, 1);
    type_text(&mut app, "One");
    press(&mut app, "enter");
    type_text(&mut app, "Two");
    send(&mut app);
    for fields in new_fields(&mut app) {
        assert_eq!(fields["labels"], json!(["web"]));
        assert_eq!(fields["customfield_7"], json!(4.0));
        assert_eq!(fields["assignee"]["displayName"], "Kim");
        assert_eq!(fields["parent"]["id"], "9");
        for left in [
            POINTS,
            SPRINT,
            "timeestimate",
            "comment",
            "worklog",
            "issuelinks",
        ] {
            assert!(!fields.contains_key(left), "{left}");
        }
    }
    let all = edits(&mut app);
    // Each has the picture of the description as a file of its own, and no other file.
    let files = all.iter().filter_map(|edit| match &edit.change {
        Change::AddFile { name, .. } => Some((edit.item, name.as_str())),
        _ => None,
    });
    let files: Vec<_> = files.collect();
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|it| it.1 == "one.png") && files[0].0 != files[1].0);
    let is_comment = |it: &Edit| matches!(it.change, Change::AddComment { .. });
    assert!(!all.iter().any(is_comment));
    // It starts where a new one starts, and not where the first one is.
    let new = new_ones(&mut app);
    assert!(new.iter().all(|(_, it)| it.status.id == TO_DO.to_string()));
}

#[gpui_kit::test]
fn a_picture_that_only_jira_knows(cx: &mut TestAppContext) {
    let mut all = with_everything();
    all.fields["attachment"][1]["filename"] = json!("one.png");
    let mut app = open_with(cx, scrum(), vec![all]);
    ready(&mut app);
    let line = "1 picture can't be found, so only its name comes along";
    split(&mut app, 1);
    assert!(has_label(&mut app, line));
    app.click("cancel");
    wait(&mut app);
    let fake = Fake {
        pictures: std::sync::Mutex::new(Some(vec!["71".into()])),
        ..Fake::default()
    };
    jira(&mut app, fake);
    split(&mut app, 1);
    assert!(!has_label(&mut app, line));
}

#[gpui_kit::test]
fn what_stays_behind(cx: &mut TestAppContext) {
    let fields = json!({"customfield_30": "Red", "timeoriginalestimate": 28800, POINTS: 8.0});
    let mut app = open_with(cx, scrum(), vec![item(1, TO_DO, fields)]);
    ready(&mut app);
    let own = ["customfield_30", "timeoriginalestimate"];
    let own = own.map(|id| field(id, "Boat", false, FieldKind::Text));
    let fake = Fake {
        edit_form: std::sync::Mutex::new(Some(own.to_vec())),
        ..Fake::default()
    };
    jira(&mut app, fake);
    split(&mut app, 1);
    let line = "These can't be filled in on a new work item, so they stay behind: Boat";
    assert!(has_label(&mut app, line));
}

#[gpui_kit::test]
fn a_required_estimate(cx: &mut TestAppContext) {
    let mut app = open(cx);
    ready(&mut app);
    store(&mut app, |store| {
        let mut form = story();
        form.push(field(POINTS, "Story points", true, FieldKind::Number));
        know_forms(store, "1", form, &May::everything());
    });
    split(&mut app, 3);
    type_text(&mut app, "One");
    send(&mut app);
    assert!(edits(&mut app).is_empty());
    let wrong = "Estimate of new work item 1, required. Fill this in";
    assert!(has_label(&mut app, wrong));
}

#[gpui_kit::test]
fn a_sprint_that_closes_meanwhile(cx: &mut TestAppContext) {
    let mut app = open(cx);
    ready(&mut app);
    split(&mut app, 1);
    type_text(&mut app, "Later");
    let list = "Where new work item 1 goes, required: Backlog";
    choose(&mut app, list, "Sprint 6");
    store(&mut app, |store| {
        let mut now = scrum();
        now.sprints.pop();
        store.save_board(&now, &[]).unwrap();
    });
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    send(&mut app);
    assert!(edits(&mut app).is_empty());
    let line = "This isn't saved. Sprint 6 isn't open any more";
    assert!(has_label(&mut app, line));
}

#[gpui_kit::test]
fn one_chain(cx: &mut TestAppContext) {
    // Nothing answers here, so all of it is offline.
    let mut app = open(cx);
    ready(&mut app);
    split(&mut app, 4);
    type_text(&mut app, "One");
    press(&mut app, "enter");
    type_text(&mut app, "Two");
    write(&mut app, "Summary of AB-4, required", "What is left");
    send(&mut app);
    let is_named =
        |it: &Edit| matches!(&it.change, Change::Field { name, .. } if name == "Summary");
    assert!(edits(&mut app).iter().any(is_named));
    let new: Vec<u64> = new_ones(&mut app).into_iter().map(|it| it.0).collect();
    let all = edits(&mut app);
    let create = |id: u64| {
        let is_it = |it: &&Edit| it.item == id && matches!(it.change, Change::Create(_));
        all.iter().find(is_it).unwrap().id
    };
    for id in &new {
        let own: Vec<&Edit> = all.iter().filter(|it| it.item == *id).collect();
        assert_eq!(own.len(), 3);
        assert!(
            matches!(&own[1].change, Change::Link { outward: false, other, kind }
            if other.id == 4 && kind["name"] == "Relates")
        );
        assert!(matches!(
            &own[2].change,
            Change::Rank {
                place: Place::After(4),
                ..
            }
        ));
        // They wait for this one only, so another that Jira refuses leaves it alone.
        assert!(own[1..].iter().all(|it| it.after == [create(*id)]));
    }
    // The last one goes below the work item first, so the first one ends right below it.
    let ranked = all
        .iter()
        .filter(|it| matches!(it.change, Change::Rank { .. }));
    let ranked: Vec<u64> = ranked.map(|it| it.item).collect();
    assert_eq!(ranked, [new[1], new[0]]);
    let own: Vec<&Edit> = all.iter().filter(|it| it.item == 4).collect();
    assert_eq!(own.len(), 1);
    assert!(own[0].after.is_empty() && own[0].state == EditState::Waiting);
    let shown = format!("Backlog: 3 4 {} {} 5 6", new[0], new[1]);
    assert!(rows(&mut app).ends_with(&shown), "{}", rows(&mut app));
}

#[gpui_kit::test]
fn link_type(cx: &mut TestAppContext) {
    let mut app = open(cx);
    ready(&mut app);
    for name in ["Issue split", "Work item split"] {
        store(&mut app, |store| {
            let kinds = [
                kind("2", "Relates", "relates to", "relates to"),
                kind("3", name, "split from", "split to"),
            ];
            store.replace_references(RefKind::LinkType, &kinds).unwrap();
        });
        split(&mut app, 3);
        type_text(&mut app, "One");
        send(&mut app);
        let all = edits(&mut app).into_iter().rev();
        let used = all.filter_map(|it| match it.change {
            Change::Link { kind, .. } => Some(kind["name"].clone()),
            _ => None,
        });
        assert!(used.collect::<Vec<_>>().contains(&json!(name)));
    }
    store(&mut app, |store| {
        store.replace_references(RefKind::LinkType, &[]).unwrap();
    });
    split(&mut app, 3);
    let line = "The new ones aren't linked to AB-3, because this site has no link for that";
    assert!(has_label(&mut app, line));
}
