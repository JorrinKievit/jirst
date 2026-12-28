use gpui_kit::{TestAppContext, size, test::TestWindowExt};
use jirst_core::{
    model::{RefKind, WorkItem},
    query::AnsweredBy,
    store::Store,
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    all_work::tests::{connect, filter, frames},
    board::tests::{
        DOING, DONE, TO_DO, boards, changed, click_label, has_label, is_on_screen, item, lists,
        news, press, store,
    },
    edit::tests::{Fake, with},
    testing::{TestApp, board, space},
};

const ME: &str = "70121:sam";

fn mine() -> Value {
    json!({"accountId": ME, "displayName": "Sam"})
}

fn text(words: &str, mentions_me: bool) -> Value {
    let mut content = vec![json!({"type": "text", "text": words})];
    if mentions_me {
        content.push(json!({"type": "mention", "attrs": {"id": ME, "text": "@Sam"}}));
    }
    json!({"type": "doc", "version": 1, "content": [{"type": "paragraph", "content": content}]})
}

/// By Kim, some hours ago.
fn comment(id: u64, hours: i64, body: Value) -> Value {
    let at = (Utc::now() - TimeDelta::hours(hours)).to_rfc3339();
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    json!({"id": id.to_string(), "author": kim, "updateAuthor": kim, "body": body,
        "created": at, "updated": at})
}

fn with_comments(id: u64, assignee: Value, comments: &[Value]) -> WorkItem {
    let fields = json!({"summary": format!("Item {id}"), "assignee": assignee,
        "comment": {"comments": comments}});
    // The version of a later test has to be newer.
    let mut item = item(id, TO_DO, fields);
    item.updated = Utc::now();
    item
}

fn assigned_to_me(id: u64, status: usize, more: Value) -> WorkItem {
    let mut fields = json!({"summary": format!("Item {id}"), "assignee": mine()});
    for (name, value) in more.as_object().unwrap() {
        fields[name] = value.clone();
    }
    item(id, status, fields)
}

fn start<'a>(
    cx: &'a mut TestAppContext,
    references: Vec<Reference>,
    items: &[WorkItem],
    fill: impl FnOnce(&mut Store),
) -> TestApp<'a> {
    let mut app = TestApp::with_copy(cx, references, |store| {
        store.set_setting("me.id", ME).unwrap();
        lists(store);
        store.save_work_items(items).unwrap();
        fill(store);
    });
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.click("entry-For you");
    frames(&mut app);
    app
}

fn page(app: &mut TestApp) -> Entity<ForYou> {
    with(app, |shell, _, _| shell.screens.for_you().unwrap())
}

/// The ids of the rows, in order.
fn rows(app: &mut TestApp) -> Vec<String> {
    let page = page(app);
    let ids = |page: &ForYou| page.rows.iter().map(|it| it.id().to_string()).collect();
    app.cx.read(|cx| ids(page.read(cx)))
}

fn open_tab(app: &mut TestApp, name: &'static str) {
    app.click(format!("tab-{name}"));
    frames(app);
}

fn panel_item(app: &mut TestApp) -> Option<u64> {
    with(app, |shell, _, cx| shell.panel.read(cx).item())
}

#[gpui_kit::test]
fn tabs(cx: &mut TestAppContext) {
    let items = [
        assigned_to_me(1, TO_DO, json!({})),
        assigned_to_me(2, DOING, json!({})),
        assigned_to_me(3, DONE, json!({})),
    ];
    let mut app = start(cx, boards(), &items, |_| {});
    for label in [
        "Recommended",
        "Assigned to me 2",
        "Starred",
        "Worked on",
        "Viewed",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
    assert!(has_label(&mut app, "Nothing needs you right now"));
    open_tab(&mut app, "starred");
    assert!(has_label(&mut app, "Nothing has a star yet"));
    app.restart();
    frames(&mut app);
    assert!(has_label(&mut app, "Nothing has a star yet"));
}

#[gpui_kit::test]
fn spaces_at_the_top(cx: &mut TestAppContext) {
    let ids = 1..=6;
    let spaces = ids
        .clone()
        .map(|id| space(&id.to_string(), &format!("S{id}"), &format!("Space {id}")));
    let boards = ids.map(|id| board(&format!("{id}0"), "Board", Some(id), "software"));
    let all = spaces.chain(boards).collect();
    let mut app = start(cx, all, &[], |store| {
        // Space 1 was open last. A board counts for its space, and each space comes once.
        for (at, what) in [
            Viewed::Board("50".into()),
            Viewed::Board("40".into()),
            Viewed::Space("3".into()),
            Viewed::Board("20".into()),
            Viewed::Space("2".into()),
            Viewed::Board("10".into()),
        ]
        .iter()
        .enumerate()
        {
            let at = Utc::now() - TimeDelta::minutes(10 - at as i64);
            store.view(what, at).unwrap();
        }
    });
    let page = page(&mut app);
    let last = app.cx.read(|cx| {
        let spaces = page.read(cx).spaces.iter();
        spaces.map(|it| it.id.clone()).collect::<Vec<_>>()
    });
    assert_eq!(last, ["1", "2", "3", "4"]);
    app.click("last-space-3");
    let open = |app: &mut TestApp| with(app, |shell, _, _| shell.current_board().map(String::from));
    assert_eq!(open(&mut app).as_deref(), Some("30"));
    app.click("entry-For you");
    frames(&mut app);
    app.click("all-spaces");
    frames(&mut app);
    app.window(|window, cx| window.input("Space 6", cx));
    app.settle();
    press(&mut app, "enter");
    assert_eq!(open(&mut app).as_deref(), Some("60"));
}

#[gpui_kit::test]
fn recommended(cx: &mut TestAppContext) {
    let today = Utc::now().date_naive();
    let due = |id, days| {
        let day = today + TimeDelta::days(days);
        assigned_to_me(id, TO_DO, json!({"duedate": day.to_string()}))
    };
    let mut items: Vec<WorkItem> = (1..=8).map(|id| due(id, id as i64 - 3)).collect();
    items.push(with_comments(
        20,
        json!({"accountId": "kim"}),
        &[
            comment(1, 5, text("Nothing for you", false)),
            comment(2, 4, text("Can you look at this", true)),
        ],
    ));
    items.push(with_comments(
        21,
        mine(),
        &[comment(3, 2, text("It is done", false))],
    ));
    let mut app = start(cx, boards(), &items, |_| {});
    let mut expected: Vec<String> = Vec::new();
    expected.extend(
        [
            "part-Overdue",
            "for-you-1",
            "for-you-2",
            "part-Due soon",
            "for-you-3",
            "for-you-4",
            "for-you-5",
            "for-you-6",
            "for-you-7",
            "all-Due soon",
            "part-Mentions",
            "talk-20-2",
            "part-Comments on your work",
            "talk-21-3",
        ]
        .map(String::from),
    );
    assert_eq!(rows(&mut app), expected);
    assert!(has_label(
        &mut app,
        "Story, AB-1 Item 1, 2 days overdue, To do"
    ));
    assert!(has_label(&mut app, "Story, AB-3 Item 3, Due today, To do"));
    let label = app.window(|window, _| window.find("talk-20-2").label().unwrap().to_string());
    assert!(
        label.starts_with("Kim mentioned you on AB-20 Item 20, 4 h ago"),
        "{label}"
    );

    app.click("all-Due soon");
    frames(&mut app);
    assert!(rows(&mut app).contains(&"for-you-8".to_string()));
    app.click("all-Due soon");
    frames(&mut app);
    assert!(!rows(&mut app).contains(&"for-you-8".to_string()));

    app.click("talk-20-2");
    frames(&mut app);
    assert_eq!(panel_item(&mut app), Some(20));
    // The comment is marked, as after a link to it.
    assert!(is_on_screen(&mut app, "goal"));
    app.click("reply-3");
    frames(&mut app);
    assert_eq!(panel_item(&mut app), Some(21));
    let written = with(&mut app, |shell, window, cx| {
        let panel = shell.panel.read(cx);
        assert!(panel.focus.contains_focused(window, cx));
        panel.written(None, cx)
    });
    assert!(written.unwrap().contains("Kim"));
}

#[gpui_kit::test]
fn nothing_for_you(cx: &mut TestAppContext) {
    let items = [with_comments(
        21,
        mine(),
        &[comment(3, 2, text("Hi", false))],
    )];
    let mut app = start(cx, boards(), &items, |_| {});
    assert_eq!(rows(&mut app), ["part-Comments on your work", "talk-21-3"]);
    store(&mut app, |store| {
        store
            .save_work_items(&[with_comments(21, mine(), &[])])
            .unwrap();
    });
    news(&mut app, changed(&[21]));
    frames(&mut app);
    assert_eq!(rows(&mut app), Vec::<String>::new());
    assert!(has_label(&mut app, "Nothing needs you right now"));
}

#[gpui_kit::test]
fn assigned(cx: &mut TestAppContext) {
    let items = [
        assigned_to_me(1, TO_DO, json!({})),
        assigned_to_me(2, DONE, json!({})),
        assigned_to_me(3, DOING, json!({})),
        item(4, TO_DO, json!({})),
    ];
    let mut app = start(cx, boards(), &items, |_| {});
    open_tab(&mut app, "assigned to me");
    let expected = ["part-In progress", "for-you-3", "part-To do", "for-you-1"];
    assert_eq!(rows(&mut app), expected);
    // The arrow keys go over the headings, and Enter opens.
    app.click("for-you-3");
    assert_eq!(panel_item(&mut app), Some(3));
    press(&mut app, "down");
    let current = with(&mut app, |shell, window, cx| {
        shell.selected_item(window, cx)
    });
    assert_eq!(current, Some(1));
    press(&mut app, "enter");
    assert_eq!(panel_item(&mut app), Some(1));
}

#[gpui_kit::test]
fn starred(cx: &mut TestAppContext) {
    let mut references = boards();
    references[0].json["favourite"] = json!(true);
    let mut app = start(cx, references, &[], |store| {
        let filters = [
            filter("100", "Mine", "assignee = Kim", true, true),
            filter("101", "Other", "assignee = Ann", false, false),
        ];
        store.replace_references(RefKind::Filter, &filters).unwrap();
        store
            .set_setting("app.starred_boards", r#"["20"]"#)
            .unwrap();
    });
    open_tab(&mut app, "starred");
    let expected = [
        "part-Boards",
        "for-you-Board-20",
        "part-Spaces",
        "for-you-Space-1",
        "part-Filters",
        "for-you-Filter-100",
    ];
    assert_eq!(rows(&mut app), expected);
    // A star that goes takes its row along.
    with(&mut app, |shell, _, cx| shell.star("20", cx));
    frames(&mut app);
    assert_eq!(rows(&mut app), expected[2..]);
    // Its own star does that too.
    app.click("for-you-star-Space-1");
    frames(&mut app);
    assert_eq!(rows(&mut app), expected[4..]);
    assert!(with(&mut app, |shell, _, _| shell
        .starred_spaces
        .is_empty()));
    app.click("for-you-Filter-100");
    frames(&mut app);
    let is_open = with(&mut app, |shell, _, cx| shell.is_filter_open("100", cx));
    assert!(is_open);
}

#[gpui_kit::test]
fn worked_on_and_viewed(cx: &mut TestAppContext) {
    let created = (Utc::now() - TimeDelta::days(3)).to_rfc3339();
    let made = json!({"creator": mine(), "created": created, "summary": "x"});
    let recent = json!({"updated": (Utc::now() - TimeDelta::days(2)).to_rfc3339()});
    let items = [item(1, TO_DO, made), item(2, TO_DO, recent)];
    let mut app = start(cx, boards(), &items, |store| {
        store
            .view(&Viewed::Item(2), Utc::now() - TimeDelta::days(40))
            .unwrap();
        store.view(&Viewed::Board("10".into()), Utc::now()).unwrap();
    });
    let fake = Fake::default();
    // One that isn't here, too.
    fake.pages
        .lock()
        .unwrap()
        .push_back(Ok((vec![2, 1, 99], None)));
    let fake = connect(&mut app, fake);
    assert!(fake.asked.lock().unwrap().is_empty());
    open_tab(&mut app, "worked on");
    let expected = ["part-In the last week", "for-you-2", "for-you-1"];
    assert_eq!(rows(&mut app), expected);
    // Not again within 15 minutes, whatever happens on the page.
    open_tab(&mut app, "viewed");
    let expected = [
        "part-Today",
        "for-you-Board-10",
        "part-Longer ago",
        "for-you-2",
    ];
    assert_eq!(rows(&mut app), expected);
    open_tab(&mut app, "worked on");
    let asked = fake.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].contains(&format!("updatedBy({ME}")), "{asked:?}");
    // Later it does.
    let long_ago = Utc::now() - ASK_EVERY;
    let jql = changed_by(ME);
    store(&mut app, |store| {
        let mut answer = store.answer(&jql).unwrap().unwrap();
        if let AnsweredBy::Jira { at, .. } = &mut answer.by {
            *at = long_ago;
        }
        store.save_answer(&jql, &answer).unwrap();
    });
    page(&mut app).update(app.cx, |page, cx| {
        page.asked = Some(long_ago);
        page.read_again(cx);
    });
    frames(&mut app);
    assert_eq!(fake.asked.lock().unwrap().len(), 2);
}

/// Of these two, at least one has another day than UTC at any moment.
#[gpui_kit::test]
fn due_in_the_time_zone_of_the_account(cx: &mut TestAppContext) {
    let zones = ["Pacific/Kiritimati", "Pacific/Pago_Pago"];
    let mut app = start(cx, boards(), &[], |_| {});
    for zone in zones {
        let today = Utc::now().with_timezone(&zone.parse::<Tz>().unwrap());
        let due = json!({"duedate": today.date_naive().to_string()});
        store(&mut app, |store| {
            store.set_setting("me.time_zone", zone).unwrap();
            store
                .save_work_items(&[assigned_to_me(1, TO_DO, due)])
                .unwrap();
        });
        news(&mut app, changed(&[1]));
        frames(&mut app);
        assert!(
            has_label(&mut app, "Story, AB-1 Item 1, Due today, To do"),
            "{zone}"
        );
    }
}

/// The row of the keyboard isn't drawn then.
#[gpui_kit::test]
fn keys_after_a_scroll(cx: &mut TestAppContext) {
    let items: Vec<_> = (1..=60)
        .map(|id| assigned_to_me(id, TO_DO, json!({})))
        .collect();
    let mut app = start(cx, boards(), &items, |_| {});
    open_tab(&mut app, "assigned to me");
    let first = rows(&mut app)[1].clone();
    app.click(first);
    frames(&mut app);
    let page = page(&mut app);
    let list = app.cx.read(|cx| page.read(cx).list.clone());
    app.window(|window, _| {
        list.scroll_by(px(1500.));
        window.refresh();
    });
    frames(&mut app);
    press(&mut app, "down");
    frames(&mut app);
    let second = rows(&mut app)[2].clone();
    let label = |app: &mut TestApp| {
        with(app, |shell, window, cx| shell.selected_item(window, cx))
            .map(|id| format!("for-you-{id}"))
    };
    assert_eq!(label(&mut app), Some(second.clone()));
    press(&mut app, "enter");
    frames(&mut app);
    assert_eq!(
        panel_item(&mut app).map(|id| format!("for-you-{id}")),
        Some(second)
    );
}

#[gpui_kit::test]
fn jira_did_not_answer(cx: &mut TestAppContext) {
    let mut app = start(cx, boards(), &[], |_| {});
    // Without a page, it fails.
    let fake = connect(&mut app, Fake::default());
    open_tab(&mut app, "worked on");
    assert!(has_label(&mut app, "Nothing here yet"));
    assert!(has_label(&mut app, "Work outside Jirst can be missing"));
    // Neither does half an answer.
    let first = Ok((vec![], Some("2".into())));
    fake.pages.lock().unwrap().push_back(first);
    click_label(&mut app, "Try again");
    frames(&mut app);
    assert!(has_label(&mut app, "Work outside Jirst can be missing"));
    fake.pages.lock().unwrap().push_back(Ok((vec![], None)));
    click_label(&mut app, "Try again");
    frames(&mut app);
    assert!(has_label(
        &mut app,
        "You didn't work on anything in the last 30 days"
    ));
    assert!(!has_label(&mut app, "Work outside Jirst can be missing"));
}

#[gpui_kit::test]
fn follows_sync(cx: &mut TestAppContext) {
    let old = comment(3, 2, text("First", false));
    let items = [with_comments(21, mine(), std::slice::from_ref(&old))];
    let mut app = start(cx, boards(), &items, |_| {});
    app.window(|window, _| window.activate_window());
    app.settle();
    app.window(|window, cx| window.hover("talk-21-3", cx));
    app.settle();
    let place = |app: &mut TestApp| app.window(|window, _| window.find("talk-21-3").bounds());
    let before = place(&mut app);
    store(&mut app, |store| {
        let asks = comment(4, 0, text("Look", true));
        store
            .save_work_items(&[with_comments(22, Value::Null, &[asks])])
            .unwrap();
    });
    news(&mut app, changed(&[22]));
    frames(&mut app);
    // It says that there is more, and nothing moves below the pointer.
    assert!(has_label(&mut app, "Show 1 new"));
    assert_eq!(place(&mut app), before);
    // It comes in once the pointer is gone.
    app.window(|window, cx| window.hover("entry-Filters", cx));
    app.settle();
    frames(&mut app);
    assert!(!has_label(&mut app, "Show 1 new"));
    let all = [
        "part-Mentions",
        "talk-22-4",
        "part-Comments on your work",
        "talk-21-3",
    ];
    assert_eq!(rows(&mut app), all);

    // Someone who scrolled keeps the row at the top in its place.
    let many: Vec<_> = (30..60)
        .map(|id| with_comments(id, mine(), &[comment(id, 3, text("Hi", false))]))
        .collect();
    let ids: Vec<u64> = (30..60).collect();
    store(&mut app, |store| {
        store.save_work_items(&many).unwrap();
    });
    news(&mut app, changed(&ids));
    frames(&mut app);
    app.click("all-Comments on your work");
    frames(&mut app);
    app.cx
        .simulate_window_resize(app.handle, size(px(1280.), px(500.)));
    frames(&mut app);
    let page = page(&mut app);
    let list = app.cx.read(|cx| page.read(cx).list.clone());
    app.window(|window, cx| {
        list.scroll_by(px(900.));
        window.hover("entry-Filters", cx);
        window.refresh();
    });
    frames(&mut app);
    let top = list.logical_scroll_top();
    let at_top = rows(&mut app)[top.item_ix].clone();
    store(&mut app, |store| {
        let asks = comment(5, 0, text("Look", true));
        store
            .save_work_items(&[with_comments(23, Value::Null, &[asks])])
            .unwrap();
    });
    news(&mut app, changed(&[23]));
    frames(&mut app);
    let now = list.logical_scroll_top();
    assert_eq!(rows(&mut app)[now.item_ix], at_top);
    assert_eq!(now.item_ix, top.item_ix + 1);
    assert_eq!(now.offset_in_item, top.offset_in_item);
}

/// Robin worked for me on work items 1 and 2.
#[gpui_kit::test]
fn agents_tab(cx: &mut TestAppContext) {
    let session = |id: &str, by: &str, state: &str| {
        let at = Utc::now().to_rfc3339();
        json!([{"sessionId": id, "state": state, "stateCategory": state, "authorAccountId": by,
            "agentAccountId": "robin", "startTime": at, "lastStateChangeAt": at}])
    };
    let with = |id, by: &str, state: &str| {
        let sessions = json!({"customfield_8": session(&format!("s{id}"), by, state)});
        item(id, TO_DO, sessions)
    };
    let items = [
        with(1, ME, "WORKING"),
        with(2, ME, "NEEDS_INPUT"),
        with(3, "kim", "WORKING"),
    ];
    let mut app = start(cx, boards(), &items, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        all.push(Reference {
            kind: RefKind::Field,
            id: "customfield_8".into(),
            name: "Agents".into(),
            json: json!({"id": "customfield_8", "name": "Agents",
                "schema": {"type": "array", "custom": "x:agent-sessions"}}),
        });
        store.replace_references(RefKind::Field, &all).unwrap();
    });
    assert!(
        !is_on_screen(&mut app, "tab-agents"),
        "nobody is an agent here"
    );
    crate::edit::tests::know_robin(&mut app);
    frames(&mut app);
    open_tab(&mut app, "agents");
    assert_eq!(rows(&mut app), ["agent-s2", "agent-s1"]);
    app.click("agent-s1");
    assert_eq!(panel_item(&mut app), Some(1));

    // The tab is still there when they are gone.
    store(&mut app, |store| {
        let bare = [1, 2].map(|id| item(id, TO_DO, json!({})));
        store.save_work_items(&bare).unwrap();
    });
    news(&mut app, changed(&[1, 2]));
    frames(&mut app);
    assert!(has_label(&mut app, "No agent worked for you yet"));
}
