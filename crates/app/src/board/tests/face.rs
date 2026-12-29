//! What cards show, and how someone chooses that.

use jirst_core::{
    board::{Cover, MOST_FIELDS},
    development::PullRequest,
    files::Files,
};

use super::*;
use crate::{
    edit::tests::Fake,
    theme::{ActiveRoles, contrast},
};

fn field(id: &str, name: &str, kind: &str, custom: &str) -> Reference {
    let schema = json!({"type": kind, "items": "string", "custom": custom});
    Reference {
        kind: RefKind::Field,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "clauseNames": [name], "schema": schema}),
    }
}

/// The fields of this test, next to the ones that every board here has.
fn more_fields(app: &mut TestApp) {
    store(app, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        all.extend([
            field("customfield_2", "Flagged", "array", "x:multicheckboxes"),
            field("customfield_3", "Story points", "number", "x:float"),
            field("customfield_4", "Development", "any", "x:devsummarycf"),
            field("customfield_5", "Notes", "string", "x:textfield"),
            field("customfield_6", "Team size", "number", "x:float"),
            field("customfield_7", "Nobody has this", "string", "x:textfield"),
            field("labels", "Labels", "array", ""),
            field("duedate", "Due date", "date", ""),
        ]);
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    news(app, SyncEvent::ReferencesChanged);
}

fn begin(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut app = start(cx, settings("10"), items);
    more_fields(&mut app);
    let large = size(px(1300.), px(1200.));
    app.cx.simulate_window_resize(app.handle, large);
    app.settle();
    app
}

pub(super) fn find(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> ElementSnapshot {
    let id = id.into();
    app.window(|window, _| window.find(id))
}

fn full() -> WorkItem {
    let long = "x".repeat(300);
    let labels: Vec<String> = (1..=12).map(|it| format!("label{it}")).collect();
    let created = (Utc::now() - TimeDelta::days(5)).to_rfc3339();
    let link = json!([
        {"id": "70", "type": {"id": "1", "inward": "is blocked by", "outward": "blocks"},
            "outwardIssue": {"id": "2", "key": "AB-2", "fields": {"summary": "x"}}},
        {"id": "71", "type": {"id": "1", "inward": "is blocked by", "outward": "blocks"},
            "inwardIssue": {"id": "900", "key": "ZZ-9", "fields": {"summary": "Far away"}}},
    ]);
    item(
        1,
        TO_DO,
        json!({"customfield_2": [{"id": "1", "value": "Impediment"}], "customfield_3": 5,
            "customfield_4": "{pullrequest={dataType=pullrequest, state=MERGED, stateCount=2}, json={}}",
            "customfield_5": long, "customfield_6": 3, "labels": labels, "duedate": "2026-12-24",
            "created": created, "issuelinks": link,
            "assignee": {"accountId": "a", "displayName": "Ann"}}),
    )
}

fn two() -> Vec<WorkItem> {
    vec![
        full(),
        item(2, DOING, json!({"parent": {"id": "1", "key": "AB-1"}})),
    ]
}

/// Tells that the status never changed.
fn no_moves(app: &mut TestApp) {
    store(app, |store| {
        let updated = store.work_item("AB-1").unwrap().unwrap().updated;
        let all = [(1, updated, Vec::new())];
        store.save_log(&all, &["status".into()]).unwrap();
    });
    news(app, changed(&[1]));
}

#[gpui_kit::test]
fn view_settings(cx: &mut TestAppContext) {
    let mut app = begin(cx, two());
    app.click("view-settings");
    let mine = "Only you see these settings. Jira doesn't share its own with other apps.";
    assert!(has_label(&mut app, mine));
    assert!(has_label(&mut app, "Show more fields: None"));
    // A filter that hides every card doesn't change what there is to choose.
    change_view(&mut app, |view| {
        view.filters.labels = vec![Some("nobody".into())]
    });
    app.click("show-fields");
    assert!(has_label(&mut app, "Due date"));
    press(&mut app, "escape");
    change_view(&mut app, |view| view.filters.labels.clear());
    app.click("show-fields");
    // Only what some card has, and not what is on every card.
    assert!(!has_label(&mut app, "Nobody has this"));
    let flags = app.window(|window, _| window.find_all_by_label("Flagged").len());
    assert_eq!(flags, 1, "only the one on the card");
    for name in ["Labels", "Due date", "Notes", "Team size"] {
        click_label(&mut app, name);
    }
    let chosen = view(&mut app).fields;
    assert_eq!(chosen, ["labels", "duedate", "customfield_5"]);
    assert_eq!(chosen.len(), MOST_FIELDS);
    assert!(has_label(
        &mut app,
        "Show more fields: Labels, Due date, Notes"
    ));
    // The keyboard skips what can't be chosen now: Enter turns off each one it comes to.
    for _ in 0..5 {
        press(&mut app, "down");
        press(&mut app, "enter");
        assert_eq!(view(&mut app).fields.len(), MOST_FIELDS - 1);
        press(&mut app, "enter");
        assert_eq!(view(&mut app).fields.len(), MOST_FIELDS);
    }
    change_view(&mut app, |view| view.fields = chosen);
    // Turned off again, there is room for another one.
    click_label(&mut app, "Labels, chosen");
    click_label(&mut app, "Team size");
    assert_eq!(
        view(&mut app).fields,
        ["duedate", "customfield_5", "customfield_6"]
    );
    press(&mut app, "escape");

    // A kanban board has no estimates.
    assert!(!is_on_screen(&mut app, "show-estimate"));
    app.click("links");
    assert!(is_on_screen(&mut app, "link-70"));
    app.click("show-links");
    assert!(!is_on_screen(&mut app, "links"));
    assert!(!is_on_screen(&mut app, "link-70"));
    app.click("show-development");
    assert!(!is_on_screen(&mut app, "development"));
    app.click("show-days");
    app.click("show-covers");
    let view = view(&mut app);
    assert_eq!(view.days, Some(false));
    assert!(!view.links && !view.development && !view.covers && view.estimate);
}

#[gpui_kit::test]
fn hide_what_every_card_has(cx: &mut TestAppContext) {
    let mut one = full();
    let parent = json!({"id": "900", "key": "ZZ-9", "fields": {"summary": "x"}});
    one.fields["parent"] = parent;
    let mut app = begin(cx, vec![one]);
    let about = |app: &mut TestApp| {
        let card = find(app, "card-AB-1");
        card.description().unwrap().to_string()
    };
    let parts = ["Hoog priority", "Ann", "Parent ZZ-9"];
    assert!(parts.iter().all(|it| about(&mut app).contains(it)));
    app.click("view-settings");
    for (switch, part) in [
        ("show-key", Some("key")),
        ("show-parent", None),
        ("show-priority", Some("priority")),
        ("show-assignee", Some("person")),
        ("show-type", None),
    ] {
        assert!(part.is_none_or(|it| is_on_screen(&mut app, it)), "{switch}");
        app.click(switch);
        assert!(
            part.is_none_or(|it| !is_on_screen(&mut app, it)),
            "{switch}"
        );
    }
    let said = about(&mut app);
    assert!(!parts.iter().any(|it| said.contains(it)), "{said}");
    // A card is still told apart by its key.
    assert_eq!(
        find(&mut app, "card-AB-1").label(),
        Some("AB-1 Work item 1")
    );
    app.restart();
    assert!(!is_on_screen(&mut app, "key"));
    app.click("view-settings");
    app.click("show-key");
    assert!(is_on_screen(&mut app, "key"));
}

#[gpui_kit::test]
fn order_on_the_card(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![full()]);
    let mut scrum = settings("10");
    scrum.kind = BoardKind::Team {
        sprints: false,
        backlog: false,
    };
    scrum.estimate = Some("customfield_3".into());
    store(&mut app, |store| store.save_board(&scrum, &[]).unwrap());
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    no_moves(&mut app);
    store(&mut app, |store| {
        let cover = Cover::Colour(CardColour::Teal);
        store.set_cover(1, Some(&cover)).unwrap();
    });
    news(&mut app, changed(&[1]));
    change_view(&mut app, |view| view.fields = vec!["duedate".into()]);
    let mut above = px(0.);
    let ids: [gpui_kit::ElementId; 3] = ["cover".into(), ("field", 0usize).into(), "key".into()];
    for id in ids {
        let top = find(&mut app, id.clone()).bounds().top();
        assert!(top > above, "{id}");
        above = top;
    }
    // From left to right, and what doesn't fit is on the next line.
    let mut before = (px(0.), px(0.));
    for id in [
        "days",
        "estimate",
        "links",
        "development",
        "flag",
        "priority",
        "person",
    ] {
        let at = find(&mut app, id).bounds().center();
        let now = (at.y, at.x);
        assert!(at.x > before.1 || at.y > before.0 + px(8.), "{id}");
        before = now;
    }
}

#[gpui_kit::test]
fn days_say_a_number(cx: &mut TestAppContext) {
    let mut app = begin(cx, two());
    // Nothing until the moves are known.
    assert!(!is_on_screen(&mut app, "days"));
    no_moves(&mut app);
    assert_eq!(
        find(&mut app, "days").label(),
        Some("5 days in this column")
    );
    let card = find(&mut app, "card-AB-1");
    let said = card.description().unwrap();
    assert!(said.contains("5 days in this column"), "{said}");
    assert!(said.contains("Flagged"), "{said}");
}

#[gpui_kit::test]
fn links_on_a_card(cx: &mut TestAppContext) {
    let mut app = begin(cx, two());
    assert!(!is_on_screen(&mut app, "link-70"));
    app.click("links");
    let first = find(&mut app, "link-70");
    // The one that is here has its own summary, and the other what the link says.
    assert_eq!(first.label(), Some("AB-2 Work item 2"));
    assert_eq!(find(&mut app, "link-71").label(), Some("ZZ-9 Far away"));
    // Without a copy there is no panel to show.
    app.click("link-71");
    let url = app.cx.opened_url().unwrap();
    assert!(url.ends_with("/browse/ZZ-9"), "{url}");
    // It follows the local copy.
    let mut renamed = item(2, DOING, json!({"summary": "Renamed"}));
    renamed.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[renamed]).unwrap());
    news(&mut app, changed(&[2]));
    assert_eq!(find(&mut app, "link-70").label(), Some("AB-2 Renamed"));

    let links = |app: &mut TestApp| {
        let item = store(app, |store| store.work_item("AB-1").unwrap().unwrap());
        item.fields["issuelinks"].as_array().unwrap().len()
    };
    app.click("unlink-70");
    app.wait(std::time::Duration::from_millis(300));
    assert_eq!(links(&mut app), 2, "it asks first");
    click_label(&mut app, "Remove");
    app.wait(std::time::Duration::from_millis(300));
    assert_eq!(links(&mut app), 1);
    assert!(!is_on_screen(&mut app, "link-70"));
    assert!(is_on_screen(&mut app, "link-71"));
    app.click("links");
    assert!(!is_on_screen(&mut app, "link-71"));
}

#[gpui_kit::test]
fn flagged(cx: &mut TestAppContext) {
    let mut app = begin(cx, two());
    change_view(&mut app, |view| view.colours.by = ColourBy::Priority);
    assert_eq!(find(&mut app, "flag").label(), Some("Flagged"));
    let area = area(&mut app);
    app.cx.read(|cx| {
        // The strip stays. That all text can be read on it is in the tests of the theme.
        let columns = &area.read(cx).open.as_ref().unwrap().columns;
        assert!(columns[TO_DO].cards[0].colour.is_some());
        let roles = cx.roles();
        assert!(contrast(roles.text, roles.flagged) >= 4.5);
    });
}

/// A red picture of 2 by 2.
fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    let image = [
        0x89u8, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 2,
        0, 0, 0, 2, 8, 2, 0, 0, 0, 0xfd, 0xd4, 0x9a, 0x73,
    ];
    bytes.extend(image);
    bytes
}

#[gpui_kit::test]
fn cover(cx: &mut TestAppContext) {
    let file = |id: &str, kind: &str, small: Value| json!({"id": id, "filename": format!("{id}.x"), "mimeType": kind, "size": 9, "thumbnail": small});
    let files = json!([
        file("7", "image/png", json!("x")),
        file("8", "application/pdf", Value::Null)
    ]);
    let mut app = begin(cx, vec![item(1, TO_DO, json!({"attachment": files}))]);
    let menu = |app: &mut TestApp, entry: &str| {
        let shell = app.shell();
        app.window(|window, cx| {
            shell.update(cx, |shell, cx| shell.open_card_menu(1, window, cx));
        });
        app.settle();
        click_label(app, entry);
        app.window(|_, _| {});
    };
    let now = |app: &mut TestApp| {
        let area = area(app);
        app.cx
            .read(|cx| area.read(cx).index().unwrap().cover(1).cloned())
    };
    change_view(&mut app, |view| view.covers = false);
    menu(&mut app, "Select cover");
    app.click("cover-Teal");
    assert_eq!(now(&mut app), Some(Cover::Colour(CardColour::Teal)));
    // Who chooses one wants to see it.
    assert!(view(&mut app).covers);
    let low = find(&mut app, "cover").bounds().size.height;

    menu(&mut app, "Select cover");
    assert!(!is_on_screen(&mut app, "cover-8"), "not a picture");
    app.click("cover-7");
    let picture = Cover::Picture {
        attachment: "7".into(),
    };
    assert_eq!(now(&mut app), Some(picture));
    // Without a connection there is no picture, and the room for it is there.
    let empty = find(&mut app, "cover").bounds().size.height;
    assert!(empty > low);
    let area = area(&mut app);
    let session = app.cx.read(|cx| area.read(cx).session.clone());
    let mut files = Files::open(&session).unwrap();
    files.put("7", false, &png()).unwrap();
    news(&mut app, SyncEvent::Offline);
    app.settle();
    let shown =
        |app: &mut TestApp| area.update(app.cx, |area, cx| area.cover_picture("7", false, cx));
    shown(&mut app);
    app.settle();
    assert!(matches!(
        shown(&mut app),
        crate::panel::rich_text::Picture::Ready(_)
    ));
    assert_eq!(find(&mut app, "cover").bounds().size.height, empty);

    menu(&mut app, "Remove cover");
    assert_eq!(now(&mut app), None);
    assert!(!is_on_screen(&mut app, "cover"));
}

#[gpui_kit::test]
fn development_on_a_card(cx: &mut TestAppContext) {
    let odd = json!({"customfield_4": "{branch={count=x}}"});
    let mut app = begin(cx, vec![full(), item(3, DOING, odd)]);
    let icons = app.window(|window, _| {
        let all = window.elements().into_iter();
        let all = all.filter(|it| it.path().last().unwrap().to_string() == "development");
        all.count()
    });
    assert_eq!(icons, 1);
    let label = "2 pull requests, merged. Show them";
    assert_eq!(find(&mut app, "development").label(), Some(label));
    app.click("development");
    // The panel has each of them.
    let selected = area(&mut app).read_with(app.cx, |it, _| it.current());
    assert_eq!(selected, Some(1));
}

#[gpui_kit::test]
fn one_pull_request_on_a_card(cx: &mut TestAppContext) {
    let one = json!({"customfield_4":
        "{pullrequest={dataType=pullrequest, state=OPEN, stateCount=1}, json={}}"});
    let mut app = begin(cx, vec![item(1, TO_DO, one)]);
    // Without a connection, Jira is the way to it.
    app.click("development");
    app.settle();
    let url = app.cx.opened_url().unwrap();
    assert!(url.ends_with("/browse/AB-1"), "{url}");
    let request = PullRequest {
        name: "Add the preview".into(),
        url: "https://example.com/pull/4".into(),
        state: None,
        is_draft: false,
    };
    let fake = Fake {
        pull_requests: std::sync::Mutex::new(Some(vec![request])),
        ..Fake::default()
    };
    let fake: Arc<dyn Questions> = Arc::new(fake);
    area(&mut app).update(app.cx, |area, _| area.set_questions(Some(fake)));
    app.click("development");
    app.settle();
    assert_eq!(app.cx.opened_url().unwrap(), "https://example.com/pull/4");
    // The card didn't take that click.
    let selected = area(&mut app).read_with(app.cx, |it, _| it.current());
    assert_eq!(selected, None);
}

#[gpui_kit::test]
fn long_values(cx: &mut TestAppContext) {
    let mut app = begin(cx, two());
    let fields = ["customfield_5", "labels"];
    change_view(&mut app, |view| {
        view.fields = fields.map(String::from).into()
    });
    let notes = find(&mut app, ("field", 0usize));
    assert_eq!(notes.label(), Some(&*format!("Notes: {}", "x".repeat(300))));
    assert!(notes.bounds().size.height < px(24.), "one line");
    let labels = find(&mut app, ("field", 1usize));
    assert!(labels.label().unwrap().ends_with("label12"));
    assert!(labels.bounds().size.height < px(24.));
    let card = find(&mut app, "card-AB-1").bounds();
    assert!(notes.bounds().right() <= card.right() && labels.bounds().right() <= card.right());
}

/// What Robin does, as Jira gives it.
fn session(category: &str) -> Value {
    let at = Utc::now().to_rfc3339();
    json!([{"sessionId": "s", "state": category, "stateCategory": category,
        "agentAccountId": "robin", "startTime": at, "lastStateChangeAt": at}])
}

/// The field with sessions is on this site, and Robin is an agent.
fn with_agents(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut app = begin(cx, items);
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        all.push(field(
            "customfield_8",
            "AgentSessions",
            "array",
            "x:agent-sessions",
        ));
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    crate::edit::tests::know_robin(&mut app);
    app
}

#[gpui_kit::test]
fn card_says_what_the_agent_does(cx: &mut TestAppContext) {
    let sessions = ["NEEDS_INPUT", "WORKING", "FINISHED"];
    let items = sessions
        .iter()
        .zip(1..)
        .map(|(state, id)| item(id, TO_DO, json!({"customfield_8": session(state)})));
    let mut app = with_agents(cx, items.collect());
    let said = |app: &mut TestApp, id: u64| {
        let card = find(app, format!("card-AB-{id}"));
        card.description().unwrap().to_string()
    };
    assert!(said(&mut app, 1).contains("Robin: Needs input"));
    assert!(said(&mut app, 2).contains("Robin: Working"));
    assert!(!said(&mut app, 3).contains("Robin"));
    let signs = |app: &mut TestApp| {
        app.window(|window, _| {
            let all = window.elements().into_iter();
            let all = all.filter(|it| it.path().last().is_some_and(|id| id.to_string() == "agent"));
            all.filter_map(|it| it.label().map(String::from))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(signs(&mut app), ["Robin: Needs input", "Robin: Working"]);
    // On a row of its own, from edge to edge below everything else.
    app.window(|window, _| {
        let card = window.find("card-AB-1").bounds();
        let row = window.within("card-AB-1").find("agent").bounds();
        let key = window.within("card-AB-1").find("key").bounds();
        let person = window.within("card-AB-1").find("person").bounds();
        assert!(row.top() >= key.bottom() && row.top() >= person.bottom());
        assert_eq!((row.left(), row.right()), (card.left(), card.right()));
        assert_eq!(row.bottom(), card.bottom());
    });

    // It shows by itself what sync noticed.
    store(&mut app, |store| {
        let mut item = store.work_item("AB-2").unwrap().unwrap();
        item.fields["customfield_8"] = session("FINISHED");
        store.save_work_items(&[item]).unwrap();
    });
    news(&mut app, changed(&[2]));
    assert_eq!(signs(&mut app), ["Robin: Needs input"]);
}

fn agents_of_columns(app: &mut TestApp, answer: Option<Vec<&str>>) -> std::sync::Arc<Fake> {
    let robin = |column: &str| (column.to_string(), vec![crate::edit::tests::robin()]);
    let agents = answer.map(|all| all.into_iter().map(robin).collect());
    let fake = std::sync::Arc::new(Fake {
        agents: std::sync::Mutex::new(agents),
        ..Fake::default()
    });
    let jira = fake.clone();
    area(app).update(app.cx, |area, _| area.set_questions(Some(jira)));
    fake
}

#[gpui_kit::test]
fn column_shows_its_agent(cx: &mut TestAppContext) {
    let mut app = with_agents(cx, two());
    let name = settings("10").columns[DOING].name.clone();
    agents_of_columns(&mut app, Some(vec![&name]));
    let of_column = |app: &mut TestApp, at: usize| {
        app.window(|window, _| {
            let sign = window.within(("column", at)).try_find("agents");
            sign.and_then(|it| it.label().map(String::from))
        })
    };
    news(&mut app, changed(&[1]));
    assert_eq!(of_column(&mut app, DOING).as_deref(), Some("Agent: Robin"));
    assert_eq!(of_column(&mut app, TO_DO), None);
    app.window(|window, cx| window.within(("column", DOING)).click("collapse", cx));
    app.settle();
    assert_eq!(of_column(&mut app, DOING).as_deref(), Some("Agent: Robin"));
}

#[gpui_kit::test]
fn column_agents_are_asked_once(cx: &mut TestAppContext) {
    let mut app = with_agents(cx, two());
    let fake = agents_of_columns(&mut app, None);
    let asked = |app: &mut TestApp| {
        news(app, changed(&[1]));
        fake.asked.lock().unwrap().len()
    };
    assert_eq!(asked(&mut app), 1);
    assert_eq!(asked(&mut app), 1, "an error is an answer for now");
    let area = area(&mut app);
    area.update(app.cx, |area, cx| {
        area.close(None, cx);
        area.open("10", false, cx);
    });
    assert_eq!(asked(&mut app), 1);
    area.update(app.cx, |area, _| {
        area.clock = || Utc::now() + TimeDelta::minutes(11)
    });
    assert_eq!(asked(&mut app), 2);
}

#[gpui_kit::test]
fn site_without_agents_gets_no_question(cx: &mut TestAppContext) {
    let mut app = begin(cx, two());
    let fake = agents_of_columns(&mut app, None);
    news(&mut app, changed(&[1]));
    assert_eq!(fake.asked.lock().unwrap().len(), 0);
}

/// Any field that has values to group by, found by its name.
#[gpui_kit::test]
fn group_by_another_field(cx: &mut TestAppContext) {
    let labels = |id, all: &[&str]| item(id, TO_DO, json!({"labels": all}));
    let items = vec![
        labels(1, &["web"]),
        labels(2, &["web", "app"]),
        labels(3, &[]),
    ];
    let mut app = begin(cx, items);
    app.click("group");
    click_in_menu(&mut app, "Another field…");
    app.wait(Duration::from_millis(300));
    type_text(&mut app, "lab");
    app.window(|_, _| {});
    press(&mut app, "enter");
    let view = view(&mut app);
    assert_eq!(
        (view.swimlanes, &*view.group_field),
        (Swimlanes::Field, "labels")
    );
    for lane in ["app, web, 1 work item", "web, 1 work item"] {
        assert!(has_label(&mut app, lane), "{lane}");
    }
    assert!(has_label(&mut app, "No Labels, 1 work item"));
    assert!(has_label(&mut app, "Stop grouping"));
}

/// As on a card in Jira, without opening it.
#[gpui_kit::test]
fn change_the_assignee_on_a_card(cx: &mut TestAppContext) {
    let mut app = begin(cx, vec![full()]);
    click_label(&mut app, "Assignee: Ann");
    app.settle();
    let is_open = app.window(|window, _| {
        let all = window.elements().into_iter();
        let mut all = all.filter_map(|it| it.label().map(ToString::to_string));
        all.any(|it| it.starts_with("Unassigned"))
    });
    assert!(is_open);
    // The card didn't take that click.
    let selected = area(&mut app).read_with(app.cx, |it, _| it.current());
    assert_eq!(selected, None);
}
