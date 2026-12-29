//! What agents did on a work item, and talking to them.

use jirst_core::edits::Change;

use super::{activity::open_on, *};
use crate::{
    board::tests::type_text,
    edit::tests::{edits, know_robin},
    panel::activity::Tab,
};

const ME: &str = "70121:sam";
const FIELD: &str = "customfield_8";

/// A session of Robin that changed this many minutes ago.
fn session(id: &str, by: Option<&str>, start: &str, category: &str, minutes: i64) -> Value {
    let at = (Utc::now() - TimeDelta::minutes(minutes)).to_rfc3339();
    json!({"sessionId": id, "state": category, "stateCategory": category,
        "authorAccountId": by, "agentAccountId": "robin", "invocationType": start,
        "startTime": at, "lastStateChangeAt": at})
}

fn opened_with(cx: &mut TestAppContext, sessions: Value) -> TestApp<'_> {
    let mut fields = json!({"reporter": {"accountId": "kim", "displayName": "Kim"},
        "project": {"id": "1", "key": "AB", "name": "Alpha", "projectTypeKey": "software"}});
    fields[FIELD] = sessions;
    let (mut app, _) = open_on(cx, Tab::Comments, fields, None);
    know_robin(&mut app);
    app
}

/// What the lines say.
fn lines(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window.elements().into_iter().filter(|it| {
            let id = it.path().last().map(ToString::to_string);
            id.is_some_and(|id| id.starts_with("session-"))
        });
        all.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

#[gpui_kit::test]
fn no_sessions_no_part(cx: &mut TestAppContext) {
    let mut app = opened_with(cx, Value::Null);
    assert_eq!(lines(&mut app), Vec::<String>::new());
    assert!(!is_on_screen(&mut app, "Agents"));
    assert!(!is_on_screen(&mut app, "talk-to-agent"));
}

#[gpui_kit::test]
fn a_line_per_session(cx: &mut TestAppContext) {
    let all = json!([
        session("a", Some("kim"), "ISSUE_ASSIGNMENT", "WORKING", 0),
        session(
            "b",
            Some("kim"),
            "ISSUE_WORKFLOW_ASSIGNMENT",
            "NEEDS_INPUT",
            5
        ),
        session("c", Some(ME), "ISSUE_COMMENT_MENTION", "FINISHED", 60),
        session("d", None, "AUTOMATION", "FINISHED", 120),
        session("e", Some("gone"), "", "FINISHED", 180),
    ]);
    let mut app = opened_with(cx, all);
    let first = [
        "Robin: Working. Assigned by Kim, just now",
        "Robin: Needs input. Moved by Kim, 5 min ago",
        "Robin: Finished. Mentioned by you, 1 h ago",
    ];
    assert_eq!(lines(&mut app), first);
    click_label(&mut app, "Show all 5");
    let all = lines(&mut app);
    assert_eq!(all[3], "Robin: Finished. Started by someone, 2 h ago");
    assert_eq!(all[4], "Robin: Finished. Started by someone, 3 h ago");
    assert!(!has(&mut app, "Show all 5"));
}

/// As in Jira: the agent works with whoever started it.
#[gpui_kit::test]
fn the_assignee_works_with_someone(cx: &mut TestAppContext) {
    let robin = json!({"accountId": "robin", "displayName": "Robin"});
    let sessions = json!([session("a", Some("kim"), "ISSUE_ASSIGNMENT", "WORKING", 0)]);
    let mut app = opened_with(cx, sessions);
    store(&mut app, |store| {
        let mut all = store.references(RefKind::Field).unwrap();
        all.retain(|it| it.id != "assignee");
        let assignee = json!({"id": "assignee", "name": "Assignee",
            "schema": {"type": "user", "system": "assignee"}});
        all.push(Reference {
            kind: RefKind::Field,
            id: "assignee".into(),
            name: "Assignee".into(),
            json: assignee,
        });
        let sessions = json!({"id": FIELD, "name": "Sessions",
            "schema": {"type": "array", "custom": "x:agent-sessions"}});
        all.push(Reference {
            kind: RefKind::Field,
            id: FIELD.into(),
            name: "Sessions".into(),
            json: sessions,
        });
        store.replace_references(RefKind::Field, &all).unwrap();
        let mut item = store.work_item("AB-1").unwrap().unwrap();
        item.fields["assignee"] = robin;
        store.save_work_items(&[item]).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    news(&mut app, changed(&[1]));
    assert!(has(&mut app, "Assignee: Robin with Kim"));
    // On its card, next to the status, in the field and in its own part.
    let signs = labels_of(&mut app, "Robin: Working");
    assert_eq!(signs, 4);
    app.click("assign-to-me");
    app.window(|_, _| {});
    assert!(matches!(edits(&mut app).pop().unwrap().change,
        Change::Assignee { to: Some(to), .. } if to.id == ME));
    assert!(!is_on_screen(&mut app, "assign-to-me"));
}

/// How many things say this.
fn labels_of(app: &mut TestApp, words: &str) -> usize {
    app.window(|window, _| {
        let all = window.elements().into_iter();
        all.filter(|it| it.label() == Some(words)).count()
    })
}

#[gpui_kit::test]
fn it_changes_while_open(cx: &mut TestAppContext) {
    let mut app = opened_with(cx, json!([session("a", None, "", "WORKING", 0)]));
    press(&mut app, "m");
    type_text(&mut app, "Half a");
    store(&mut app, |store| {
        let mut item = store.work_item("AB-1").unwrap().unwrap();
        item.fields[FIELD] = json!([session("a", None, "", "FINISHED", 0)]);
        store.save_work_items(&[item]).unwrap();
    });
    news(&mut app, changed(&[1]));
    assert_eq!(
        lines(&mut app),
        ["Robin: Finished. Started by someone, just now"]
    );
    // Whoever writes goes on in the same place.
    type_text(&mut app, " comment");
    let panel = panel(&mut app);
    app.window(|_, _| {});
    let text = app.cx.read(|cx| panel.read(cx).written(None, cx));
    assert_eq!(text.as_deref(), Some("Half a comment"));
}

#[gpui_kit::test]
fn mention_the_agent(cx: &mut TestAppContext) {
    let mut app = opened_with(cx, json!([session("a", None, "", "NEEDS_INPUT", 0)]));
    press(&mut app, "m");
    type_text(&mut app, "Hello");
    app.click("talk-to-agent");
    type_text(&mut app, "go on");
    press(&mut app, "secondary-enter");
    let sent = edits(&mut app).pop().unwrap().change;
    let Change::AddComment { body, .. } = sent else {
        panic!("{sent:?}")
    };
    assert_eq!(jirst_core::adf::plain(&body), "Hello @Robin go on");
    // A mention, and not only a text that looks like one.
    assert!(body.to_string().contains(r#""id":"robin""#));
}

/// An internal note is plain text, so a mention in it wakes nobody.
#[gpui_kit::test]
fn no_mention_on_a_request(cx: &mut TestAppContext) {
    let mut app = opened_with(cx, json!([session("a", None, "", "NEEDS_INPUT", 0)]));
    store(&mut app, |store| {
        let mut item = store.work_item("AB-1").unwrap().unwrap();
        item.fields["project"]["projectTypeKey"] = json!("service_desk");
        store.save_work_items(&[item]).unwrap();
    });
    news(&mut app, changed(&[1]));
    assert_eq!(lines(&mut app).len(), 1);
    assert!(!is_on_screen(&mut app, "talk-to-agent"));
    assert!(is_on_screen(&mut app, "open-chat"));
}

#[gpui_kit::test]
fn sessions_in_the_history(cx: &mut TestAppContext) {
    let event = |at: i64, session: &str, value: &str| Event {
        at: Utc::now() - TimeDelta::minutes(at),
        by: Person {
            id: "kim".into(),
            name: "Kim".into(),
            email: None,
        },
        field: session.into(),
        name: "AgentSession".into(),
        from: None,
        to: Some(format!("session {session} changed")),
        from_id: None,
        to_id: Some(value.into()),
    };
    let events = vec![
        event(4, "a", r#"{"v": 1, "eventType": "STARTED"}"#),
        event(3, "a", r#"{"v": 1, "eventType": "COMPLETED"}"#),
        event(2, "a", r#"{"v": 1, "eventType": "FAILED"}"#),
        event(1, "a", "nonsense"),
        event(0, "of-old", r#"{"v": 1, "eventType": "STARTED"}"#),
    ];
    let mut fields = json!({});
    fields[FIELD] = json!([session("a", None, "", "FINISHED", 0)]);
    let (mut app, fake) = open_on(cx, Tab::History, fields, None);
    know_robin(&mut app);
    *fake.history.lock().unwrap() = Some(events);
    // It is asked again, although `updated` is the same.
    store(&mut app, |store| {
        let mut item = store.work_item("AB-1").unwrap().unwrap();
        item.fields[FIELD] = json!([session("a", None, "", "WORKING", -1)]);
        store.save_work_items(&[item]).unwrap();
    });
    news(&mut app, changed(&[1]));
    app.wait(REST);
    let said = labels(&mut app, Role::ListItem);
    for words in [
        "Robin started working",
        "Robin finished",
        "Robin failed",
        "Agent session changed",
        "An agent started working",
    ] {
        assert!(
            said.iter().any(|it| it.starts_with(words)),
            "{words}: {said:?}"
        );
    }
    assert!(
        !said
            .iter()
            .any(|it| it.contains("of-old") || it.contains("session a"))
    );
}
