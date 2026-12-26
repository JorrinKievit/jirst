//! Writing, changing and deleting comments.

use std::time::Duration;

use gpui_kit::{Entity, px};
use jirst_core::{adf, store::Draft};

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

/// The comments are below everything else.
fn make_room(app: &mut TestApp) {
    let large = gpui_kit::size(px(1200.), px(1100.));
    app.cx.simulate_window_resize(app.handle, large);
    app.settle();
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
    make_room(&mut app);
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
#[track_caller]
fn field(app: &mut TestApp, id: Option<&str>) -> String {
    let panel = panel(app);
    app.window(|_, _| {});
    app.cx
        .read(|cx| panel.read(cx).written(id, cx))
        .expect("there is no field")
}

fn said(app: &mut TestApp) -> Vec<String> {
    let all = edits(app).into_iter().filter_map(|edit| match edit.change {
        Change::AddComment { body, .. } => Some(adf::plain(&body)),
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
        window.press("secondary-enter", cx);
        window.press("secondary-enter", cx);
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
    press(&mut app, "secondary-enter");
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
    press(&mut app, "secondary-enter");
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
    press(&mut app, "secondary-enter");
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
    press(&mut app, "secondary-enter");
    assert!(edits(&mut app).is_empty());
    app.wait(Duration::from_secs(1));
    app.restart();
    make_room(&mut app);
    app.click("card-AB-1");
    check(&mut app);
}

#[gpui_kit::test]
fn cancel_new_comment(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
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
    make_room(&mut app);
    // Someone changed it elsewhere in the meantime. That still has to come out.
    save(&mut app, vec![comment("5", ME, text("Other"))]);
    app.click("card-AB-1");
    assert_eq!(field(&mut app, None), "Still writing");
    app.wait(Duration::from_secs(1));
    assert_eq!(field(&mut app, Some("5")), "One and");
    let places = |app: &mut TestApp| store(app, |store| store.draft_places(1).unwrap());
    assert_eq!(places(&mut app), ["comment", "comment:5", "comment:5:was"]);

    write(&mut app);
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    app.wait(Duration::from_secs(1));
    assert_eq!(places(&mut app), ["comment:5", "comment:5:was"]);
    write(&mut app);
    type_text(&mut app, "x");
    app.wait(Duration::from_secs(1));
    assert_eq!(places(&mut app).len(), 3);
    press(&mut app, "secondary-enter");
    assert_eq!(places(&mut app), ["comment:5", "comment:5:was"]);
    press(&mut app, "end");
    app.window(|_, _| {});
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
        press(&mut app, "secondary-enter");
        assert!(edits(&mut app).is_empty());
    }
}

/// The keyboard goes back to the panel, which stays open, and keys are shortcuts again.
#[gpui_kit::test]
fn escape_keeps_it(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    assert!(!is_on_screen(&mut app, "toolbar"));
    write(&mut app);
    type_text(&mut app, "word");
    press(&mut app, "secondary-a");
    app.click("bold");
    assert_eq!(field(&mut app, None), "**word**");
    press(&mut app, "secondary-k");
    assert!(!is_on_screen(&mut app, "palette"));
    press(&mut app, "escape");
    press(&mut app, "i");
    assert!(is_on_screen(&mut app, "panel"));
    assert_eq!(field(&mut app, None), "**word**");
    assert!(matches!(edits(&mut app)[0].change, Change::Assignee { .. }));
}

/// From before there was an editor.
#[gpui_kit::test]
fn draft_in_markdown(cx: &mut TestAppContext) {
    let mut app = open(cx);
    store(&mut app, |store| {
        let draft = Draft::Markdown("Still **bold**".into());
        store.set_draft(1, "comment", Some(&draft)).unwrap();
    });
    app.click("card-AB-1");
    write(&mut app);
    press(&mut app, "secondary-enter");
    let Change::AddComment { body, .. } = &edits(&mut app)[0].change else {
        panic!()
    };
    assert!(adf::same(body, &text("Still **bold**")), "{body}");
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
                id.is_some_and(|id| id.starts_with("suggestion-"))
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
    let expected = "sam\\@example.com [@Kit Far](mention:kit)";
    assert_eq!(field(&mut app, None), expected);
    // It is one thing to the keyboard.
    press(&mut app, "backspace");
    press(&mut app, "backspace");
    assert_eq!(field(&mut app, None), "sam\\@example.com");
    press(&mut app, "secondary-z");
    press(&mut app, "secondary-z");
    assert_eq!(field(&mut app, None), expected);
    press(&mut app, "secondary-enter");
    let Change::AddComment { body, .. } = &edits(&mut app)[0].change else {
        panic!()
    };
    assert!(body.to_string().contains(r#""id":"kit""#), "{body}");

    // A list that was closed doesn't stay closed in the next comment.
    write(&mut app);
    type_text(&mut app, "@zo");
    press(&mut app, "escape");
    press(&mut app, "secondary-enter");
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
    assert_eq!(field(&mut app, Some("5")), "One **two!**");
    app.click("save-comment");
    assert!(!is_on_screen(&mut app, "save-comment"));
    let edits = edits(&mut app);
    let Change::EditComment { id, from, to, .. } = &edits[0].change else {
        panic!("{:?}", edits[0])
    };
    assert_eq!(id, "5");
    assert_eq!((from, to), (&text("One **two**"), &text("One **two!**")));
}

#[gpui_kit::test]
fn comment_with_a_table(cx: &mut TestAppContext) {
    let cell = json!({"type": "tableCell", "attrs": {}, "content": text("x")["content"]});
    let row = json!({"type": "tableRow", "content": [cell]});
    let table = json!({"type": "doc", "version": 1,
        "content": [{"type": "table", "attrs": {"layout": "wide"}, "content": [row]},
            text("After")["content"][0]]});
    let mut app = with_comments(cx, vec![comment("5", ME, table.clone())]);
    app.click("change-comment-5");
    type_text(&mut app, "wards");
    press(&mut app, "secondary-enter");
    let Change::EditComment { from, to, .. } = &edits(&mut app)[0].change else {
        panic!()
    };
    assert_eq!(*from, table);
    // What nobody touched is as it was.
    assert!(to["content"][0]["attrs"]["layout"] == "wide");
    assert!(adf::plain(to).ends_with("Afterwards"), "{to}");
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

/// Work item 1 is a request, with these comments.
fn request(cx: &mut TestAppContext, comments: Vec<Value>) -> TestApp<'_> {
    let mut app = with_comments(cx, vec![]);
    let fields = json!({"status": status(TO_DO).json, "comment": {"comments": comments},
        REQUEST: {"requestType": {"id": "1"}}});
    let mut item = item(1, TO_DO, fields);
    item.updated = Utc::now() + TimeDelta::seconds(9);
    store(&mut app, |store| store.save_work_items(&[item]).unwrap());
    super::service_space(&mut app);
    news(&mut app, changed(&[1]));
    app
}

fn notes(app: &mut TestApp) -> Vec<String> {
    let all = edits(app).into_iter().filter_map(|edit| match edit.change {
        Change::AddNote { text } => Some(text),
        _ => None,
    });
    all.collect()
}

/// In a note the mention is text, and what someone types comes after it.
#[gpui_kit::test]
fn mention_in_a_note(cx: &mut TestAppContext) {
    let mut app = request(cx, vec![comment("5", "kim", text("Broken"))]);
    app.click("reply-comment-5");
    type_text(&mut app, "Yes");
    press(&mut app, "secondary-enter");
    assert_eq!(notes(&mut app), ["@Someone Yes"]);
}

/// Nobody writes to a customer by mistake: there is no field before someone chose.
#[gpui_kit::test]
fn choose_first(cx: &mut TestAppContext) {
    let mut app = request(cx, vec![]);
    write(&mut app);
    type_text(&mut app, "Lost");
    press(&mut app, "secondary-enter");
    assert!(edits(&mut app).is_empty());
    assert!(!is_on_screen(&mut app, "save-comment"));
    app.click("reply-to-customer");
    assert!(has_label(&mut app, "The customer can read this."));
    type_text(&mut app, "Hello");
    app.click("save-comment");
    let all = edits(&mut app);
    assert!(matches!(
        &all[0].change,
        Change::AddComment {
            to_customer: true,
            ..
        }
    ));
    // The next one can be for someone else.
    assert!(is_on_screen(&mut app, "add-note"));
}

/// Jira takes only text for a note, so what someone types stays as it is.
#[gpui_kit::test]
fn note_is_plain(cx: &mut TestAppContext) {
    let mut app = request(cx, vec![]);
    // The keyboard is on the first button.
    write(&mut app);
    press(&mut app, "enter");
    assert!(is_on_screen(&mut app, "note-field") && is_on_screen(&mut app, "why-plain"));
    type_text(&mut app, "Not **our** fault");
    press(&mut app, "secondary-enter");
    assert_eq!(notes(&mut app), ["Not **our** fault"]);
    // Tab goes on instead of indenting.
    app.click("add-note");
    type_text(&mut app, "One");
    press(&mut app, "tab");
    press(&mut app, "enter");
    assert_eq!(notes(&mut app), ["Not **our** fault", "One"]);
    assert!(said(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "add-note"));
}

/// What someone wrote for the team never ends up in a reply to the customer.
#[gpui_kit::test]
fn drafts_stay_apart(cx: &mut TestAppContext) {
    let mut app = request(cx, vec![]);
    write(&mut app);
    app.click("add-note");
    type_text(&mut app, "Secret");
    app.click("card-AB-2");
    app.click("card-AB-1");
    assert!(has_label(&mut app, "Continue internal note"));
    app.click("reply-to-customer");
    assert_eq!(field(&mut app, None), "");
    app.click("cancel-new-comment");
    app.click("add-note");
    assert_eq!(field(&mut app, None), "Secret");
}

/// Sync can tell that it is a request while someone writes.
#[gpui_kit::test]
fn becomes_a_request(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    write(&mut app);
    type_text(&mut app, "For us");
    let fields = json!({"status": status(TO_DO).json, REQUEST: {"requestType": {"id": "1"}}});
    let mut now = item(1, TO_DO, fields);
    now.updated = Utc::now() + TimeDelta::seconds(9);
    store(&mut app, |store| store.save_work_items(&[now]).unwrap());
    super::service_space(&mut app);
    news(&mut app, changed(&[1]));
    press(&mut app, "secondary-enter");
    assert!(edits(&mut app).is_empty());
    assert!(!is_on_screen(&mut app, "save-comment"));
    assert!(is_on_screen(&mut app, "became-request"));
    app.click("reply-to-customer");
    assert_eq!(field(&mut app, None), "For us");
}

#[gpui_kit::test]
fn change_on_a_request(cx: &mut TestAppContext) {
    let mut note = comment("6", ME, text("Two"));
    note["jsdPublic"] = json!(false);
    let mut app = request(cx, vec![comment("5", ME, text("One")), note]);
    for (id, public) in [("5", true), ("6", false)] {
        app.click(format!("change-comment-{id}"));
        type_text(&mut app, "!");
        press(&mut app, "secondary-enter");
        let last = edits(&mut app).pop().unwrap();
        let Change::EditComment { to_customer, .. } = last.change else {
            panic!("{last:?}")
        };
        assert_eq!(to_customer, public);
    }
}

/// It was for the team when someone started to change it.
#[gpui_kit::test]
fn change_becomes_public(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![comment("5", ME, text("One"))]);
    app.click("change-comment-5");
    type_text(&mut app, "!");
    let fields = json!({"status": status(TO_DO).json, REQUEST: {"requestType": {"id": "1"}},
        "comment": {"comments": [comment("5", ME, text("One"))]}});
    let mut now = item(1, TO_DO, fields);
    now.updated = Utc::now() + TimeDelta::seconds(9);
    store(&mut app, |store| store.save_work_items(&[now]).unwrap());
    super::service_space(&mut app);
    news(&mut app, changed(&[1]));
    // Going away doesn't count as knowing it.
    app.click("card-AB-2");
    app.click("card-AB-1");
    app.click("save-comment");
    assert!(edits(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "comment-problem"));
    app.click("save-comment");
    assert_eq!(edits(&mut app).len(), 1);
}

/// A reply that should have been a note goes along, and doesn't stay behind as a reply.
#[gpui_kit::test]
fn reply_becomes_a_note(cx: &mut TestAppContext) {
    let mut app = request(cx, vec![]);
    write(&mut app);
    app.click("reply-to-customer");
    type_text(&mut app, "For us");
    app.click("other-readers");
    press(&mut app, "secondary-enter");
    assert_eq!(notes(&mut app), ["For us"]);
    app.click("reply-to-customer");
    assert_eq!(field(&mut app, None), "");

    // Unless someone went on with the reply.
    type_text(&mut app, "A");
    app.click("other-readers");
    type_text(&mut app, "x");
    app.click("other-readers");
    type_text(&mut app, "B");
    app.click("other-readers");
    press(&mut app, "secondary-enter");
    assert_eq!(notes(&mut app), ["For us", "Ax"]);
    app.click("reply-to-customer");
    assert_eq!(field(&mut app, None), "AB");
}

/// A note next to it leaves a reply alone, also after a restart.
#[gpui_kit::test]
fn note_next_to_a_reply(cx: &mut TestAppContext) {
    let mut app = request(cx, vec![comment("5", "kim", text("Broken"))]);
    app.click("reply-to-customer");
    type_text(&mut app, "Dear customer");
    app.click("reply-comment-5");
    type_text(&mut app, "Hm");
    press(&mut app, "secondary-enter");
    assert_eq!(notes(&mut app), ["@Someone Hm"]);
    app.click("card-AB-2");
    app.click("card-AB-1");
    app.click("add-note");
    assert_eq!(field(&mut app, None), "");
    type_text(&mut app, "Two");
    press(&mut app, "secondary-enter");
    assert!(has_label(&mut app, "Continue reply to customer"));
    app.click("reply-to-customer");
    assert_eq!(field(&mut app, None), "Dear customer");
}

/// A draft for the team is no reply, also when it became a request in the meantime.
#[gpui_kit::test]
fn old_draft(cx: &mut TestAppContext) {
    let mut app = request(cx, vec![]);
    app.click("card-AB-2");
    store(&mut app, |store| {
        let draft = Draft::Document(text("For us"));
        store.set_draft(1, "comment", Some(&draft)).unwrap();
    });
    app.click("card-AB-1");
    assert!(is_on_screen(&mut app, "became-request"));
    app.click("add-note");
    assert_eq!(field(&mut app, None), "For us");
}

/// In a service space, but no customer asked for it.
#[gpui_kit::test]
fn not_a_request(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    super::service_space(&mut app);
    write(&mut app);
    assert!(!is_on_screen(&mut app, "add-note"));
    type_text(&mut app, "Hello");
    press(&mut app, "secondary-enter");
    assert_eq!(said(&mut app), ["Hello"]);
}

#[gpui_kit::test]
fn note_that_shows(cx: &mut TestAppContext) {
    let mut app = request(cx, vec![]);
    app.sync_says(SyncEvent::NoteShows { key: "AB-1".into() });
    let said = app
        .shell()
        .read_with(app.cx, |it, _| it.editing.said.borrow().clone());
    assert_eq!(said, ["The customer can see your note on AB-1"]);
}

/// Without the kind of space, nobody knows who would read it.
#[gpui_kit::test]
fn unknown_space(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![comment("5", ME, text("One"))]);
    store(&mut app, |store| {
        store.replace_references(RefKind::Space, &[]).unwrap()
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    assert!(is_on_screen(&mut app, "comment-in-browser"));
    for id in ["write-comment", "change-comment-5", "delete-comment-5"] {
        assert!(!is_on_screen(&mut app, id), "{id}");
    }
}

fn pages() -> Vec<jirst_core::ask::Page> {
    let page = |id: &str, title: &str| jirst_core::ask::Page {
        id: id.into(),
        title: title.into(),
        space: "Docs".into(),
        url: format!("https://example.atlassian.net/wiki/spaces/DOC/pages/{id}"),
    };
    vec![page("7", "Quote rules"), page("8", "Prices")]
}

#[gpui_kit::test]
fn link_a_page(cx: &mut TestAppContext) {
    let mut app = with_comments(cx, vec![]);
    assert!(!is_on_screen(&mut app, "add-page"));
    store(&mut app, |store| {
        store.set_setting("site.confluence", "true").unwrap()
    });
    news(&mut app, changed(&[1]));
    jira(
        &mut app,
        Fake {
            confluence: Mutex::new(Some(pages())),
            ..Fake::default()
        },
    );
    app.click("add-page");
    app.wait(REST);
    assert!(has_label(&mut app, "Quote rules, in Docs"));
    type_text(&mut app, "pri");
    app.wait(REST);
    press(&mut app, "enter");
    let all = edits(&mut app);
    assert!(
        matches!(&all[0].change, Change::WebLink { id: None, url, title }
        if title == "Prices" && url.ends_with("/pages/8"))
    );
    app.click("add-page");
    app.click("create-page");
    let new = "https://example.atlassian.net/wiki/create-content/page";
    assert_eq!(app.cx.opened_url().as_deref(), Some(new));
    assert!(!is_on_screen(&mut app, "create-page"));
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
