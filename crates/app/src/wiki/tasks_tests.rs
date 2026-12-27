//! Lists of action items, and ticking them there and in a page. There is no sync here: what
//! Confluence says is made up, and what goes over the line is tested with the edits, in the core.

use std::{sync::Arc, time::Duration};

use chrono::{Days, Local, NaiveDate, NaiveTime, TimeDelta, Utc};
use gpui_kit::{TestAppContext, test::TestWindowExt};
use jirst_core::wiki::{
    Content, Task, WikiEvent,
    edits::{Why, WikiEdit, WikiState},
};
use serde_json::{Value, json};

use super::{
    action_tests::Made,
    edit_tests::{in_editor, is_editing, stored},
    page_tests::{click_id, content, go, on_page, open, publish, says, settle, text, wiki, with},
    screens::WikiScreen,
};
use crate::{
    board::tests::{has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
};

const ME: &str = "70121:sam";

fn in_days(days: i64) -> NaiveDate {
    let today = Local::now().date_naive();
    match days < 0 {
        true => today - Days::new(days.unsigned_abs()),
        false => today + Days::new(days as u64),
    }
}

/// On page 2, from Kim to this person.
fn task(id: u64, words: &str, due: Option<NaiveDate>) -> Task {
    let start = due.map(|it| it.and_time(NaiveTime::MIN).and_utc());
    let day = start.map(
        |it| json!({"type": "date", "attrs": {"timestamp": it.timestamp_millis().to_string()}}),
    );
    let mut line = vec![json!({"type": "text", "text": words})];
    line.extend(day);
    Task {
        id,
        page: 2,
        local: format!("t{id}"),
        doc: json!({"type": "doc", "version": 1,
            "content": [{"type": "paragraph", "content": line}]}),
        done: false,
        assigned: Some(ME.into()),
        due: start,
        by: Some("kim".into()),
        at: Utc::now() + TimeDelta::seconds(id as i64),
        done_by: None,
        done_at: None,
    }
}

fn to(app: &mut TestApp, screen: WikiScreen) {
    with(app, |shell, window, cx| {
        shell.go(Screen::Wiki(screen), window, cx);
    });
    settle(app);
}

/// The copy has these as those of this person.
fn mine(app: &mut TestApp, tasks: &[Task]) {
    wiki(app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap();
        store.put_people(&[(ME.into(), "Sam".into())]).unwrap();
        store.replace_tasks(tasks).unwrap();
    });
    says(app, WikiEvent::Tasks);
}

/// What Confluence would answer about others. `None` without a connection.
fn answers(app: &mut TestApp, tasks: Option<Vec<Task>>) -> Arc<Made> {
    let made = Arc::new(Made::default());
    *made.tasks.lock().unwrap() = tasks;
    let around = made.clone();
    with(app, move |shell, _, _| shell.wiki.around = Some(around));
    made
}

fn label(app: &mut TestApp, id: String) -> Option<String> {
    app.window(|window, _| Some(window.try_find(id)?.label()?.to_string()))
}

fn rows(app: &mut TestApp) -> Vec<u64> {
    let mut all: Vec<_> = (1..10)
        .filter_map(|id| {
            app.window(|window, _| {
                let row = window.try_find(format!("task-{id}"))?;
                Some((row.bounds().top(), id))
            })
        })
        .collect();
    all.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    all.into_iter().map(|it| it.1).collect()
}

fn is_ticked(app: &mut TestApp, id: u64) -> bool {
    let label = label(app, format!("task-{id}")).expect("the row is there");
    assert!(
        label.contains(", done") != label.contains(", to do"),
        "{label}"
    );
    label.contains(", done")
}

fn edits(app: &mut TestApp) -> Vec<WikiEdit> {
    app.wait(Duration::from_millis(300));
    settle(app);
    wiki(app, |store| store.edits().unwrap())
}

/// The list reads the copy at most once per second.
fn rest(app: &mut TestApp) {
    for _ in 0..2 {
        app.wait(Duration::from_secs(1));
        settle(app);
    }
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    to(&mut app, WikiScreen::Tasks);
    let nothing = label(&mut app, "nothing".into()).unwrap();
    assert!(
        nothing.starts_with("Your tasks aren't here yet"),
        "{nothing}"
    );
    let late = in_days(-3);
    let given = Task {
        assigned: Some("kim".into()),
        by: Some(ME.into()),
        ..task(4, "sing", None)
    };
    let all = [
        task(1, "whenever", None),
        task(2, "soon ", Some(in_days(2))),
        task(3, "call ", Some(late)),
        given,
    ];
    mine(&mut app, &all);
    // The late one first, and those without a day last.
    assert_eq!(rows(&mut app), [3, 2, 1]);
    for part in ["part-Overdue", "part-Due", "part-No date"] {
        assert!(is_on_screen(&mut app, part), "{part}");
    }
    let day = crate::releases::date(late);
    assert_eq!(
        label(&mut app, "task-3".into()).unwrap(),
        format!("call {day}, to do, due {day}, overdue, Long page · People · from Kim")
    );
    assert!(has_label(&mut app, "Assigned to me 3"));
    click_id(&mut app, "tab-created by me");
    assert_eq!(rows(&mut app), [4]);
    let label = label(&mut app, "task-4".into()).unwrap();
    assert_eq!(label, "sing, to do, Long page · People · for Kim");
    click_id(&mut app, "tasks-done");
    let nothing = self::label(&mut app, "nothing".into()).unwrap();
    assert!(nothing.starts_with("Nothing done yet"), "{nothing}");
}

/// The row stays where it is with the keyboard on it, so another press takes it back.
#[gpui_kit::test]
fn focus_after_ticking(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let all = [1, 2, 3].map(|id| task(id, "x", Some(in_days(id as i64))));
    mine(&mut app, &all);
    to(&mut app, WikiScreen::Tasks);
    with(&mut app, |shell, window, cx| {
        let page = shell.tasks_page().unwrap();
        gpui_kit::Focusable::focus_handle(page.read(cx), cx).focus(window, cx);
    });
    press(&mut app, "down");
    press(&mut app, "space");
    let sent = edits(&mut app);
    assert_eq!(sent.len(), 1);
    assert_eq!((&*sent[0].step, &*sent[0].about), ("tick", "t2"));
    assert!(sent[0].is_on());
    rest(&mut app);
    assert_eq!(rows(&mut app), [1, 2, 3]);
    assert!(is_ticked(&mut app, 2));
    // The next key goes on from there.
    press(&mut app, "down");
    press(&mut app, "space");
    rest(&mut app);
    assert!(is_ticked(&mut app, 3));
    press(&mut app, "up");
    press(&mut app, "space");
    rest(&mut app);
    assert!(!is_ticked(&mut app, 2));
    // With "Undo" in the message too.
    app.click("tick-1");
    rest(&mut app);
    assert!(is_ticked(&mut app, 1));
    click_id(&mut app, "undo-around");
    rest(&mut app);
    assert!(!is_ticked(&mut app, 1));
    // Someone who comes back sees only what is left.
    to(&mut app, WikiScreen::Home);
    to(&mut app, WikiScreen::Tasks);
    rest(&mut app);
    assert_eq!(rows(&mut app), [1, 2]);
    click_id(&mut app, "tasks-done");
    assert_eq!(rows(&mut app), [3]);
}

#[gpui_kit::test]
fn refused_tick(cx: &mut TestAppContext) {
    let mut app = open(cx);
    mine(&mut app, &[task(1, "x", None)]);
    to(&mut app, WikiScreen::Tasks);
    app.click("tick-1");
    rest(&mut app);
    assert!(is_ticked(&mut app, 1));
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::NoTask);
        store.stand_in_answer(2, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    rest(&mut app);
    assert!(!is_ticked(&mut app, 1));
}

/// One that this person can only look at says why.
#[gpui_kit::test]
fn not_allowed(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let page = Content {
            operations: Some(vec!["read".into()]),
            ..content(2, "Long page")
        };
        store.put_content(&[page]).unwrap();
    });
    mine(&mut app, &[task(1, "x", None)]);
    to(&mut app, WikiScreen::Tasks);
    app.click("tick-1");
    assert!(edits(&mut app).is_empty());
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert_eq!(said, "You can only look at this");
    assert!(!is_ticked(&mut app, 1));
}

/// Without a connection there are only those that the copy has, and it says so.
#[gpui_kit::test]
fn space_without_a_connection(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let made = answers(&mut app, None);
    mine(&mut app, &[task(1, "mine", None)]);
    to(&mut app, WikiScreen::SpaceTasks { space: "7".into() });
    rest(&mut app);
    assert_eq!(rows(&mut app), [1]);
    assert!(has_label(&mut app, "Only tasks that you have or gave"));
    let theirs = Task {
        assigned: Some("kim".into()),
        ..task(2, "theirs", None)
    };
    *made.tasks.lock().unwrap() = Some(vec![task(1, "mine", None), theirs]);
    click_id(&mut app, "ask-again");
    rest(&mut app);
    assert_eq!(rows(&mut app), [1, 2]);
    assert!(!has_label(&mut app, "Only tasks that you have or gave"));
    let label = label(&mut app, "task-2".into()).unwrap();
    assert_eq!(label, "theirs, to do, Long page · for Kim · from Kim");
    // A page that this person lost takes its tasks along.
    wiki(&mut app, |store| store.remove(&[2]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![2]));
    assert_eq!(rows(&mut app), [0; 0]);
}

/// What Confluence said before the tick doesn't take it back once that arrived.
#[gpui_kit::test]
fn tick_arrives_in_an_asked_list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let theirs = Task {
        assigned: Some("kim".into()),
        ..task(1, "theirs", None)
    };
    let made = answers(&mut app, Some(vec![theirs]));
    mine(&mut app, &[]);
    to(&mut app, WikiScreen::PageTasks { id: "2".into() });
    rest(&mut app);
    app.click("tick-1");
    rest(&mut app);
    assert!(is_ticked(&mut app, 1));
    // No connection for the question after it.
    *made.tasks.lock().unwrap() = None;
    let sent = edits(&mut app);
    wiki(&mut app, |store| _ = store.drop_edit(sent[0].id).unwrap());
    says(&mut app, WikiEvent::Edits);
    rest(&mut app);
    assert!(is_ticked(&mut app, 1));
}

fn list(state: &str) -> Value {
    json!({"type": "taskList", "attrs": {"localId": "l"}, "content": [
        {"type": "taskItem", "attrs": {"localId": "a", "state": state},
            "content": [{"type": "text", "text": "call Bob"}]},
        {"type": "taskItem", "attrs": {"localId": "b", "state": "TODO"},
            "content": [{"type": "text", "text": "write"}]}]})
}

fn page_with_tasks(app: &mut TestApp) {
    wiki(app, |store| {
        let text = text("Long page", vec![list("TODO")], 1);
        store.put_text(2, &text).unwrap();
    });
    go(app, 2);
}

fn states(doc: &Value) -> Vec<Value> {
    let all = doc["content"][0]["content"].as_array().unwrap();
    all.iter().map(|it| it["attrs"]["state"].clone()).collect()
}

#[gpui_kit::test]
fn tick_while_reading(cx: &mut TestAppContext) {
    let mut app = open(cx);
    page_with_tasks(&mut app);
    crate::board::tests::click_label(&mut app, "write");
    let sent = edits(&mut app);
    let sent: Vec<_> = sent.iter().map(|it| (&*it.step, &*it.about)).collect();
    assert_eq!(sent, [("tick", "b")]);
    assert!(!is_editing(&mut app));
    let shown =
        |app: &mut TestApp| on_page(app, |page, _| states(&page.text.as_ref().unwrap().doc));
    assert_eq!(shown(&mut app), ["TODO", "DONE"]);
    assert!(!on_page(&mut app, |page, _| page.has_newer()));
    crate::board::tests::click_label(&mut app, "write");
    edits(&mut app);
    assert_eq!(shown(&mut app), ["TODO", "TODO"]);
}

/// The open editor keeps what someone typed, and gets the tick.
#[gpui_kit::test]
fn tick_while_editing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    page_with_tasks(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    assert!(is_editing(&mut app));
    press(&mut app, "secondary-end");
    type_text(&mut app, " more");
    stored(&mut app);
    // From the list, while the page is in the side panel.
    with(&mut app, |shell, _, cx| {
        shell
            .tick_task((2, "a".into()), true, "call Bob", cx)
            .detach();
    });
    assert_eq!(edits(&mut app).len(), 1);
    // Confluence has it, in a new version.
    let edit = edits(&mut app)[0].id;
    wiki(&mut app, |store| _ = store.drop_edit(edit).unwrap());
    publish(&mut app, vec![list("DONE")], 2);
    stored(&mut app);
    let doc = in_editor(&mut app, |it, cx| it.text.read(cx).document().unwrap());
    assert_eq!(states(&doc), ["DONE", "TODO"]);
    assert!(doc.to_string().contains("write more"));
}

/// What the copy says before it has the last press doesn't move the box back.
#[gpui_kit::test]
fn news_between_two_presses(cx: &mut TestAppContext) {
    let mut app = open(cx);
    page_with_tasks(&mut app);
    let state = |page: &super::page::PageView| states(&page.text.as_ref().unwrap().doc);
    on_page(&mut app, |page, cx| {
        page.tick(0, cx);
        page.read(cx);
        assert_eq!(state(page), ["DONE", "TODO"]);
        page.tick(0, cx);
        page.tick(1, cx);
        page.read(cx);
        assert_eq!(state(page), ["TODO", "DONE"]);
    });
    edits(&mut app);
    on_page(&mut app, |page, cx| {
        page.read(cx);
        assert_eq!(state(page), ["TODO", "DONE"]);
    });
}

/// Who may only look can't press the box in the text either.
#[gpui_kit::test]
fn page_to_look_at(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let page = Content {
            operations: Some(vec!["read".into()]),
            ..content(2, "Long page")
        };
        store.put_content(&[page]).unwrap();
    });
    page_with_tasks(&mut app);
    // The box is only a picture then.
    assert!(!has_label(&mut app, "write"));
}

/// News that waits for the pointer doesn't hide what is ticked.
#[gpui_kit::test]
fn tick_while_news_waits(cx: &mut TestAppContext) {
    let mut app = open(cx);
    mine(&mut app, &[task(1, "x", None)]);
    to(&mut app, WikiScreen::Tasks);
    app.window(|window, _| window.activate_window());
    settle(&mut app);
    app.click("tick-1");
    rest(&mut app);
    assert!(is_ticked(&mut app, 1));
    // The pointer is still there.
    mine(&mut app, &[task(1, "x", None), task(2, "y", None)]);
    rest(&mut app);
    assert!(is_on_screen(&mut app, "show-new"));
    assert_eq!(rows(&mut app), [1]);
    app.click("tick-1");
    rest(&mut app);
    assert!(!is_ticked(&mut app, 1));
    // One that is gone says so.
    mine(&mut app, &[task(2, "y", None)]);
    rest(&mut app);
    assert_eq!(rows(&mut app), [1]);
    app.click("tick-1");
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert_eq!(said, "This action item isn't there any more");
}

/// Another screen can tick what an old answer has.
#[gpui_kit::test]
fn tick_from_elsewhere(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let theirs = Task {
        assigned: Some("kim".into()),
        ..task(1, "theirs", None)
    };
    let made = answers(&mut app, Some(vec![theirs]));
    mine(&mut app, &[]);
    to(&mut app, WikiScreen::PageTasks { id: "2".into() });
    rest(&mut app);
    *made.tasks.lock().unwrap() = None;
    to(&mut app, WikiScreen::Home);
    with(&mut app, |shell, _, cx| {
        shell.tick_task((2, "t1".into()), true, "x", cx).detach();
    });
    let sent = edits(&mut app);
    rest(&mut app);
    wiki(&mut app, |store| _ = store.drop_edit(sent[0].id).unwrap());
    says(&mut app, WikiEvent::Edits);
    rest(&mut app);
    with(&mut app, |shell, window, cx| shell.back(window, cx));
    rest(&mut app);
    click_id(&mut app, "tasks-done");
    assert!(is_ticked(&mut app, 1));
}
