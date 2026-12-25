//! Writing, changing and deleting comments.

use std::time::Duration;

use gpui_kit::Entity;
use jirst_core::adf;

use super::{super::assignee::REST, *};
use crate::panel::Panel;

/// The one who is signed in.
const ME: &str = "70121:sam";

fn comment(id: &str, author: &str, body: Value) -> Value {
    json!({"id": id, "author": {"accountId": author, "displayName": "Someone"}, "body": body,
        "created": "2026-01-05T10:00:00.000+0000", "updated": "2026-01-05T10:00:00.000+0000"})
}

fn text(markdown: &str) -> Value {
    adf::from_markdown(markdown)
}

/// Work item 1 with these comments, as Jira has them.
fn save(app: &mut TestApp, comments: Vec<Value>) {
    let fields = json!({"status": status(TO_DO).json, "comment": {"comments": comments},
        "reporter": {"accountId": "zoe", "displayName": "Zoe"}});
    let mut item = item(1, TO_DO, fields);
    item.updated = Utc::now() + TimeDelta::seconds(5);
    store(app, |store| store.save_work_items(&[item]).unwrap());
    news(app, changed(&[1]));
}

/// Work item 1 is in the panel, with these comments.
fn with_comments(cx: &mut TestAppContext, comments: Vec<Value>) -> TestApp<'_> {
    let mut app = open(cx);
    store(&mut app, |store| {
        // Sync does this.
        store.set_setting("me.id", ME).unwrap();
        store.set_setting("me.name", "Sam").unwrap();
    });
    save(&mut app, comments);
    app.click("card-AB-1");
    app
}

fn panel(app: &mut TestApp) -> Entity<Panel> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).panel().clone())
}

/// Puts the keyboard in the field for a new comment.
fn write(app: &mut TestApp) {
    let panel = panel(app);
    app.window(|window, cx| panel.update(cx, |panel, cx| panel.write_comment(window, cx)));
    app.settle();
    app.window(|_, _| {});
}

/// What is in the field for a new comment, or in the one of this comment.
fn field(app: &mut TestApp, id: Option<&str>) -> String {
    let panel = panel(app);
    app.window(|_, _| {});
    app.cx
        .read(|cx| panel.read(cx).written(id, cx))
        .expect("there is no field")
}

fn said(app: &mut TestApp) -> Vec<String> {
    let all = edits(app).into_iter().filter_map(|edit| match edit.change {
        Change::AddComment { body } => Some(adf::plain(&body)),
        _ => None,
    });
    all.collect()
}

fn state(app: &mut TestApp) -> Option<String> {
    app.window(|window, _| {
        let state = window.try_find("comment-state")?;
        state.label().map(ToString::to_string)
    })
}

#[gpui_kit::test]
fn comment_shows_at_once(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
    type_text(&mut app, "It is **done**");
    app.click("save-comment");
    assert_eq!(said(&mut app), ["It is done"]);
    assert_eq!(field(&mut app, None), "");
    assert_eq!(state(&mut app).as_deref(), Some("Sending…"));
    assert!(has_label(&mut app, "Comment by Sam"));
    app.sync_says(SyncEvent::Offline);
    assert_eq!(state(&mut app).as_deref(), Some("Waiting for a connection"));
    // Twice in a row is still once.
    write(&mut app);
    type_text(&mut app, "Two");
    app.window(|window, cx| {
        window.press("ctrl-enter", cx);
        window.press("ctrl-enter", cx);
    });
    app.settle();
    assert_eq!(said(&mut app), ["It is done", "Two"]);
}

/// Also when it is the last one of many.
#[gpui_kit::test]
fn new_comment_is_in_view_in_every_order(cx: &mut TestAppContext) {
    let all = (1..=30).map(|id| comment(&id.to_string(), "kim", text("Old")));
    let mut app = with_comments(cx, all.collect());
    app.click("comment-order");
    click_label(&mut app, "Oldest first");
    write(&mut app);
    type_text(&mut app, "New");
    press(&mut app, "ctrl-enter");
    let id = edits(&mut app)[0].id;
    assert!(is_on_screen(&mut app, format!("comment-edit-{id}")));
}

#[gpui_kit::test]
fn disk_is_full(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
    type_text(&mut app, "A long story");
    // It can't be saved for another reason, which goes the same way.
    store(&mut app, |store| store.remove_work_items(&[1]).unwrap());
    app.click("save-comment");
    assert_eq!(field(&mut app, None), "A long story");
    let reason = "This isn't saved. This work item is gone, or you can't see it any more";
    assert!(has_label(&mut app, reason));
    type_text(&mut app, "!");
    assert!(!has_label(&mut app, reason));
}

#[gpui_kit::test]
fn changed_while_sending(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![comment("5", ME, text("One"))]);
    write(&mut app);
    type_text(&mut app, "One");
    app.click("save-comment");
    let edit = edits(&mut app)[0].clone();
    let own = format!("edit-{}", edit.id);
    app.click(format!("change-comment-{own}"));
    type_text(&mut app, " and two");
    set(&mut app, edit.id, EditState::Sending, true, None);
    app.click("save-comment");
    let wait = "This comment is on its way. Save again once Jira has it.";
    assert!(has_label(&mut app, wait));
    assert_eq!(field(&mut app, Some(&own)), "One and two");

    // It arrived, and has the id of Jira now.
    let mut arrived = comment("77", ME, text("One"));
    // The clock of this computer is ahead.
    arrived["created"] = json!((edit.made - TimeDelta::seconds(5)).to_rfc3339());
    let all = vec![comment("5", ME, text("One")), arrived];
    // Jirst sees it before it knows that it is this one.
    save(&mut app, all.clone());
    assert_eq!(field(&mut app, Some(&own)), "One and two");
    store(&mut app, |store| {
        store
            .set_edit_state(edit.id, EditState::Waiting, false, None)
            .unwrap();
        assert!(store.discard_edit(edit.id).unwrap());
    });
    save(&mut app, all);
    assert_eq!(field(&mut app, Some("77")), "One and two");
    assert!(!has_label(&mut app, wait));
    app.click("save-comment");
    let edits = edits(&mut app);
    let Change::EditComment { id, to, .. } = &edits[0].change else {
        panic!("{:?}", edits[0])
    };
    assert_eq!((&**id, adf::plain(to)), ("77", "One and two".into()));
}

/// What someone wrote is still there when the comment isn't.
#[gpui_kit::test]
fn deleted_while_changing(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![comment("5", ME, text("One"))]);
    app.click("change-comment-5");
    type_text(&mut app, " more");
    save(&mut app, vec![]);
    assert_eq!(field(&mut app, Some("5")), "One more");
    assert!(is_on_screen(&mut app, "comment-is-gone"));
    app.click("save-comment");
    assert_eq!(said(&mut app), ["One more"]);
    assert!(!is_on_screen(&mut app, "comment-is-gone"));
}

/// A new one would be for everyone.
#[gpui_kit::test]
fn restricted_comment_that_is_gone(cx: &mut TestAppContext) {
    let mut secret = comment("5", ME, text("One"));
    secret["visibility"] = json!({"type": "role", "value": "Admins", "identifier": "Admins"});
    let mut app = with_comments(cx, vec![secret]);
    app.click("change-comment-5");
    type_text(&mut app, " more");
    save(&mut app, vec![]);
    let check = |app: &mut TestApp| {
        assert_eq!(field(app, Some("5")), "One more");
        let why = "This comment is gone. Only Admins could see it, and a new one would be for \
                   everyone. Copy your text to keep it.";
        assert!(has_label(app, why));
        app.click("save-comment");
        assert!(edits(app).is_empty());
    };
    check(&mut app);
    press(&mut app, "ctrl-enter");
    assert!(edits(&mut app).is_empty());
    app.wait(Duration::from_secs(1));
    app.restart();
    app.click("card-AB-1");
    check(&mut app);
}

#[gpui_kit::test]
fn cancel_new_comment(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
    app.click("preview");
    app.click("cancel-new-comment");
    assert!(!is_on_screen(&mut app, "save-comment"));
    write(&mut app);
    type_text(&mut app, "Never mind");
    app.wait(Duration::from_secs(1));
    app.click("cancel-new-comment");
    assert_eq!(field(&mut app, None), "Never mind");
    app.click("ok");
    assert_eq!(field(&mut app, None), "");
    assert!(!is_on_screen(&mut app, "save-comment"));
    let places = store(&mut app, |store| store.draft_places(1).unwrap());
    assert!(places.is_empty());
}

#[gpui_kit::test]
fn draft_stays(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![comment("5", ME, text("One"))]);
    write(&mut app);
    type_text(&mut app, "Still wri");
    app.click("change-comment-5");
    type_text(&mut app, " and");
    app.click("card-AB-2");
    assert_eq!(field(&mut app, None), "");
    app.click("card-AB-1");
    assert_eq!(field(&mut app, None), "Still wri");
    assert_eq!(field(&mut app, Some("5")), "One and");
    // Right after a key.
    write(&mut app);
    type_text(&mut app, "ting");
    app.restart();
    // Someone changed it elsewhere in the meantime. That still has to come out.
    save(&mut app, vec![comment("5", ME, text("Other"))]);
    app.click("card-AB-1");
    assert_eq!(field(&mut app, None), "Still writing");
    app.click("cancel-comment");
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    assert_eq!(field(&mut app, Some("5")), "One and");
    let places = |app: &mut TestApp| store(app, |store| store.draft_places(1).unwrap());
    assert_eq!(places(&mut app), ["comment", "comment:5", "comment:5:was"]);

    write(&mut app);
    press(&mut app, "ctrl-a");
    press(&mut app, "backspace");
    app.wait(Duration::from_secs(1));
    assert_eq!(places(&mut app), ["comment:5", "comment:5:was"]);
    write(&mut app);
    type_text(&mut app, "x");
    app.wait(Duration::from_secs(1));
    assert_eq!(places(&mut app).len(), 3);
    press(&mut app, "ctrl-enter");
    assert_eq!(places(&mut app), ["comment:5", "comment:5:was"]);
    app.click("save-comment");
    assert!(places(&mut app).is_empty());
    let edits = edits(&mut app);
    let Change::EditComment { from, .. } = &edits[1].change else {
        panic!("{:?}", edits[1])
    };
    assert_eq!(adf::plain(from), "One");
}

#[gpui_kit::test]
fn refused_comment(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
    type_text(&mut app, "Some **news**");
    app.click("save-comment");
    let id = edits(&mut app)[0].id;
    let refuse = |app: &mut TestApp| {
        let reason = "You can't comment here".into();
        set(app, id, EditState::Refused { reason }, false, None);
    };
    refuse(&mut app);
    let refused = "Jira refused this: You can't comment here";
    assert_eq!(state(&mut app).as_deref(), Some(refused));
    // It isn't also at the top of the panel.
    assert!(!is_on_screen(&mut app, format!("panel-retry-{id}")));
    app.click(format!("copy-comment-{id}"));
    let copied = app.cx.read_from_clipboard().unwrap().text();
    assert_eq!(copied.as_deref(), Some("Some **news**"));
    app.click(format!("retry-comment-{id}"));
    assert_eq!(edits(&mut app)[0].state, EditState::Waiting);
    refuse(&mut app);
    app.click(format!("discard-comment-{id}"));
    assert_eq!(edits(&mut app).len(), 1);
    app.click("ok");
    assert!(edits(&mut app).is_empty());
    assert_eq!(state(&mut app), None);
}

#[gpui_kit::test]
fn nothing_to_say(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
    for typed in ["", "  "] {
        type_text(&mut app, typed);
        app.click("save-comment");
        press(&mut app, "ctrl-enter");
        assert!(edits(&mut app).is_empty());
    }
}

#[gpui_kit::test]
fn buttons_and_keys(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
    type_text(&mut app, "word");
    for (button, expected) in [
        ("bold", "**word**"),
        ("italic", "*word*"),
        ("strike", "~~word~~"),
        ("code", "`word`"),
        ("heading", "### word"),
        ("bullets", "- word"),
        ("numbers", "1. word"),
        ("quote", "> word"),
        ("link", "[word]()"),
    ] {
        press(&mut app, "ctrl-a");
        app.click(button);
        assert_eq!(field(&mut app, None), expected, "{button}");
        press(&mut app, "ctrl-z");
        assert_eq!(field(&mut app, None), "word", "{button}");
    }
    for (key, expected) in [
        ("ctrl-b", "**word**"),
        ("ctrl-i", "*word*"),
        ("ctrl-k", "[word]()"),
    ] {
        press(&mut app, "ctrl-a");
        press(&mut app, key);
        assert_eq!(field(&mut app, None), expected, "{key}");
        press(&mut app, "ctrl-z");
        assert_eq!(field(&mut app, None), "word", "{key}");
    }
    assert!(!is_on_screen(&mut app, "palette"));
    press(&mut app, "ctrl-a");
    app.click("mention-someone");
    assert_eq!(field(&mut app, None), "word @");
    press(&mut app, "ctrl-z");
    press(&mut app, "escape");
    press(&mut app, "end");
    app.click("mention-someone");
    assert_eq!(field(&mut app, None), "word @");
    press(&mut app, "escape");
    press(&mut app, "backspace");
    // The keyboard goes back to the panel, which stays open, and keys are shortcuts again.
    press(&mut app, "escape");
    press(&mut app, "i");
    assert!(is_on_screen(&mut app, "panel"));
    assert_eq!(field(&mut app, None), "word ");
    assert!(matches!(edits(&mut app)[0].change, Change::Assignee { .. }));
}

#[gpui_kit::test]
fn preview(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
    type_text(&mut app, "# Plan\n\n- one");
    app.click("preview");
    assert!(is_on_screen(&mut app, "comment-preview"));
    assert!(!has_label(&mut app, "Add a comment"));
    // Letters aren't shortcuts for the work item.
    press(&mut app, "i");
    assert!(edits(&mut app).is_empty());
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "comment-preview"));
    type_text(&mut app, "!");
    assert_eq!(field(&mut app, None), "# Plan\n\n- one!");
    app.click("preview");
    app.click("preview");
    type_text(&mut app, "?");
    assert_eq!(field(&mut app, None), "# Plan\n\n- one!?");
    app.click("preview");
    press(&mut app, "ctrl-enter");
    assert_eq!(said(&mut app).len(), 1);
}

#[gpui_kit::test]
fn mention(cx: &mut TestAppContext) {
    let known = |id: &str, name: &str| Person {
        id: id.into(),
        name: name.into(),
        email: None,
    };
    let mut app = open(cx);
    save(&mut app, vec![]);
    let fake = Fake {
        people: Mutex::new(vec![known("kim", "Kim"), known("kit", "Kit Far")]),
        ..Fake::default()
    };
    let fake = Arc::new(fake);
    let to_ask = fake.clone();
    panel(&mut app).update(app.cx, |panel, _| panel.questions = Some(to_ask));
    app.click("card-AB-1");
    let names = |app: &mut TestApp| -> Vec<String> {
        app.window(|_, _| {});
        app.peek(|window, _| {
            let rows = window.find_all_by_role(Role::ListBoxOption).into_iter();
            // The list of boards has some too.
            let rows = rows.filter(|it| {
                let id = it.path().last().map(ToString::to_string);
                id.is_some_and(|id| id.starts_with("mention"))
            });
            rows.filter_map(|it| it.label().map(ToString::to_string))
                .collect()
        })
    };
    write(&mut app);
    type_text(&mut app, "sam@example.com ");
    assert!(names(&mut app).is_empty());
    type_text(&mut app, "@");
    // Who is on this work item comes first.
    assert_eq!(names(&mut app), ["Zoe", "Kim", "Lee"]);
    type_text(&mut app, "ki");
    assert_eq!(names(&mut app), ["Kim"]);
    app.wait(REST);
    assert_eq!(*fake.asked.lock().unwrap(), ["ki"]);
    assert_eq!(names(&mut app), ["Kim", "Kit Far"]);

    // Escape closes only the list, and it stays closed for this one.
    press(&mut app, "escape");
    assert!(names(&mut app).is_empty());
    type_text(&mut app, "m");
    assert!(names(&mut app).is_empty());
    for _ in 0..4 {
        press(&mut app, "backspace");
    }
    type_text(&mut app, "@ki");
    app.wait(REST);
    press(&mut app, "down");
    press(&mut app, "enter");
    let expected = "sam@example.com [@Kit Far](mention:kit) ";
    assert_eq!(field(&mut app, None), expected);
    // It is one thing to the keyboard.
    press(&mut app, "backspace");
    press(&mut app, "backspace");
    assert_eq!(field(&mut app, None), "sam@example.com ");
    press(&mut app, "ctrl-z");
    press(&mut app, "ctrl-z");
    assert_eq!(field(&mut app, None), expected);
    press(&mut app, "ctrl-enter");
    let Change::AddComment { body } = &edits(&mut app)[0].change else {
        panic!()
    };
    assert!(body.to_string().contains(r#""id":"kit""#), "{body}");

    // A list that was closed doesn't stay closed in the next comment.
    write(&mut app);
    type_text(&mut app, "@zo");
    press(&mut app, "escape");
    press(&mut app, "ctrl-enter");
    write(&mut app);
    type_text(&mut app, "@");
    assert!(!names(&mut app).is_empty());
}

#[gpui_kit::test]
fn edit_own_comment(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![comment("5", ME, text("One **two**"))]);
    app.click("change-comment-5");
    assert_eq!(field(&mut app, Some("5")), "One **two**");
    // Nothing changed, so nothing is asked.
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "change-comment-5"));
    assert!(!is_on_screen(&mut app, "cancel-comment"));

    app.click("change-comment-5");
    type_text(&mut app, "!");
    press(&mut app, "escape");
    assert!(has_label(&mut app, "Discard your changes?"));
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    assert_eq!(field(&mut app, Some("5")), "One **two**!");
    app.click("save-comment");
    assert!(!is_on_screen(&mut app, "save-comment"));
    let edits = edits(&mut app);
    let Change::EditComment { id, from, to } = &edits[0].change else {
        panic!("{:?}", edits[0])
    };
    assert_eq!(id, "5");
    assert_eq!((from, to), (&text("One **two**"), &text("One **two**!")));
}

#[gpui_kit::test]
fn edit_that_would_lose_something(cx: &mut TestAppContext) {
    let cell = json!({"type": "tableCell", "content": text("x")["content"]});
    let row = json!({"type": "tableRow", "content": [cell]});
    let table = json!({"type": "doc", "version": 1,
        "content": [{"type": "table", "content": [row]}]});
    let mut app = with_comments(cx, vec![comment("5", ME, table)]);
    assert!(!is_on_screen(&mut app, "change-comment-5"));
    assert!(is_on_screen(&mut app, "edit-in-browser"));
    assert!(is_on_screen(&mut app, "delete-comment-5"));
}

#[gpui_kit::test]
fn only_your_own(cx: &mut TestAppContext) {
    let comments = vec![
        comment("5", "kim", text("One")),
        comment("6", ME, text("Two")),
    ];
    let mut app = with_comments(cx, comments);
    for (id, mine) in [("5", false), ("6", true)] {
        for act in ["change", "delete"] {
            let id = format!("{act}-comment-{id}");
            assert_eq!(is_on_screen(&mut app, id.clone()), mine, "{id}");
        }
    }
}

#[gpui_kit::test]
fn delete_asks_first(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![comment("5", ME, text("One"))]);
    app.click("delete-comment-5");
    assert!(has_label(&mut app, "Delete this comment?"));
    assert!(edits(&mut app).is_empty());
    click_label(&mut app, "Delete");
    assert!(!is_on_screen(&mut app, "comment-5"));
    let id = edits(&mut app)[0].id;
    let reason = "Not yours".into();
    set(&mut app, id, EditState::Refused { reason }, false, None);
    assert!(is_on_screen(&mut app, "comment-5"));
}

#[gpui_kit::test]
fn service_space(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![comment("5", ME, text("One"))]);
    store(&mut app, |store| {
        let space = Reference {
            kind: RefKind::Space,
            id: "1".into(),
            name: "Alpha".into(),
            json: json!({"id": "1", "key": "AB", "projectTypeKey": "service_desk"}),
        };
        store.replace_references(RefKind::Space, &[space]).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    assert!(is_on_screen(&mut app, "comment-in-browser"));
    for id in ["write-comment", "change-comment-5", "delete-comment-5"] {
        assert!(!is_on_screen(&mut app, id), "{id}");
    }
}

/// `M` opens the work item of the selected card with the keyboard in the field, and scrolls there.
#[gpui_kit::test]
fn comment_with_a_key(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let lines = "Line\n\n".repeat(80);
    let fields = json!({"status": status(TO_DO).json, "description": text(&lines)});
    store(&mut app, |store| {
        store.save_work_items(&[item(1, TO_DO, fields)]).unwrap()
    });
    news(&mut app, changed(&[1]));
    press(&mut app, "j");
    press(&mut app, "m");
    type_text(&mut app, "m is a letter here");
    assert_eq!(field(&mut app, None), "m is a letter here");
    app.window(|_, _| {});
    app.peek(|window, _| {
        let (field, panel) = (window.find("write-comment"), window.find("panel"));
        let (field, panel) = (field.bounds(), panel.bounds());
        assert!(field.top() > panel.top() && field.bottom() < panel.bottom());
    });
}
