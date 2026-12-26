//! Writing the summary and the description, and ticking tasks.

use gpui_kit::test::TestEventExt;
use jirst_core::{ask::FieldKind, edits::Change};

use super::{
    fields::{asks, field, open, saved, show, wait},
    *,
};
use crate::{
    board::tests::{click_label, has_label, type_text},
    edit::tests::edits,
    testing::session,
};

fn form() -> Vec<FormField> {
    vec![
        FormField {
            required: true,
            ..field("summary", "Summary", FieldKind::Text)
        },
        field("description", "Description", FieldKind::LongText),
    ]
}

fn text(markdown: &str) -> Value {
    adf::from_markdown(markdown)
}

fn with_text<'a>(cx: &'a mut TestAppContext, markdown: &str) -> TestApp<'a> {
    open(cx, json!({"description": text(markdown)}), form())
}

/// What is in the editor of the description. `None` when it isn't open.
fn written(app: &mut TestApp) -> Option<String> {
    let panel = panel(app);
    app.window(|_, _| {});
    app.cx.read(|cx| panel.read(cx).description_text(cx))
}

/// The description that the panel shows.
fn shown(app: &mut TestApp) -> String {
    let panel = panel(app);
    app.cx.read(|cx| {
        let fields = &panel.read(cx).content().unwrap().item.fields;
        adf::plain(&fields["description"])
    })
}

/// What the description became, and what it was.
#[track_caller]
fn described(app: &mut TestApp) -> (Value, Value) {
    match saved(app) {
        Change::Field {
            field, from, to, ..
        } if field == "description" => (from, to),
        change => panic!("{change:?}"),
    }
}

/// Someone else saved this in Jira.
fn arrives(app: &mut TestApp, fields: Value) {
    let mut item = item(1, TO_DO, fields);
    item.updated = Utc::now() + TimeDelta::seconds(5);
    store(app, |store| store.save_work_items(&[item]).unwrap());
    news(app, changed(&[1]));
}

fn is_editing(app: &mut TestApp) -> bool {
    is_on_screen(app, "write-description")
}

#[gpui_kit::test]
fn description(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One **two**");
    app.click("description-text");
    assert_eq!(written(&mut app).as_deref(), Some("One **two**"));
    type_text(&mut app, "!");
    press(&mut app, "secondary-enter");
    assert!(!is_editing(&mut app));
    // At once.
    assert_eq!(shown(&mut app), "One two!");
    let (from, to) = described(&mut app);
    assert_eq!(from, text("One **two**"));
    assert!(adf::same(&to, &text("One **two!**")), "{to}");

    press(&mut app, "e");
    assert!(is_editing(&mut app));
    // Nothing changed, so nothing is asked and nothing is saved.
    press(&mut app, "escape");
    assert!(!is_editing(&mut app));
    press(&mut app, "e");
    app.click("save-description");
    assert!(!is_editing(&mut app) && edits(&mut app).is_empty());

    for leave in ["escape", "cancel"] {
        app.click("change-description");
        type_text(&mut app, "x");
        match leave {
            "escape" => press(&mut app, "escape"),
            _ => app.click("cancel-description"),
        }
        assert!(has(&mut app, "Discard your changes?"), "{leave}");
        app.click("ok");
        assert!(!is_editing(&mut app) && edits(&mut app).is_empty());
        assert!(!is_on_screen(&mut app, "unsaved-description"));
    }

    // Without anything in it.
    press(&mut app, "e");
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    app.click("save-description");
    assert!(has(&mut app, "Add a description"));
    assert_eq!(described(&mut app).1, Value::Null);
    arrives(&mut app, json!({"description": null}));
    app.click("add-description");
    type_text(&mut app, "New");
    app.click("save-description");
    let (from, to) = described(&mut app);
    assert!(from.is_null() && adf::plain(&to) == "New");
}

#[gpui_kit::test]
fn description_that_nobody_can_change(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({"description": text("- [ ] One")}), vec![]);
    for id in ["change-description", "change-summary"] {
        assert!(!is_on_screen(&mut app, id), "{id}");
    }
    assert!(labels(&mut app, Role::CheckBox).is_empty());
    press(&mut app, "e");
    app.settle();
    assert!(!is_editing(&mut app));
}

#[gpui_kit::test]
fn draft_of_a_description(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    press(&mut app, "m");
    type_text(&mut app, "A comment");
    app.click("change-description");
    type_text(&mut app, " two");
    app.click("close-panel");
    let unsaved = "You have unsaved changes";
    show(&mut app);
    assert!(has(&mut app, unsaved) && !is_editing(&mut app));
    app.click("keep-editing");
    assert_eq!(written(&mut app).as_deref(), Some("One two"));
    // Right after a key.
    type_text(&mut app, " three");
    app.restart();
    // Someone changed it in the meantime.
    arrives(&mut app, json!({"description": text("Other")}));
    asks(&mut app, Some(Ok(form())));
    show(&mut app);
    assert!(has(&mut app, unsaved));
    let comment = panel(&mut app);
    let comment = app.cx.read(|cx| comment.read(cx).written(None, cx));
    assert_eq!(comment.as_deref(), Some("A comment"));
    press(&mut app, "e");
    assert_eq!(written(&mut app).as_deref(), Some("One two three"));
    assert!(is_on_screen(&mut app, "description-changed"));
    app.click("save-description");
    assert!(!has(&mut app, unsaved));
    // So Jira's text comes out as a conflict.
    assert_eq!(described(&mut app).0, text("One"));
    let places = store(&mut app, |store| store.draft_places(1).unwrap());
    assert_eq!(places, ["comment"]);

    press(&mut app, "e");
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    app.click("close-panel");
    show(&mut app);
    // An empty one counts too.
    assert!(has(&mut app, unsaved));
    app.click("discard-draft");
    app.click("ok");
    assert!(!has(&mut app, unsaved) && shown(&mut app) == "Other");
}

#[gpui_kit::test]
fn changed_meanwhile(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    press(&mut app, "e");
    type_text(&mut app, " mine");
    arrives(
        &mut app,
        json!({"description": text("One"), "labels": ["x"]}),
    );
    assert!(!is_on_screen(&mut app, "description-changed"));
    arrives(&mut app, json!({"description": text("Theirs")}));
    assert!(is_on_screen(&mut app, "description-changed"));
    assert!(!is_on_screen(&mut app, "their-description"));
    app.click("show-theirs");
    assert!(is_on_screen(&mut app, "their-description"));
    assert_eq!(written(&mut app).as_deref(), Some("One mine"));
    app.click("save-description");

    // What sync does when Jira has another text than the one that someone started with.
    let id = edits(&mut app)[0].id;
    let theirs = text("Theirs");
    store(&mut app, |store| {
        let state = jirst_core::edits::EditState::Conflict { theirs };
        store.set_edit_state(id, state, false, None).unwrap();
    });
    news(&mut app, changed(&[1]));
    assert!(has(&mut app, "Yours: One mine") && has(&mut app, "Theirs: Theirs"));
}

#[gpui_kit::test]
fn tick_a_task(cx: &mut TestAppContext) {
    let tasks = json!({"type": "doc", "version": 1, "content": [{"type": "taskList",
        "attrs": {"localId": "a"}, "content": [
            {"type": "taskItem", "attrs": {"localId": "b", "state": "TODO"},
                "content": [{"type": "text", "text": "Boat"}]},
            {"type": "taskItem", "attrs": {"localId": "c", "state": "DONE"},
                "content": [{"type": "text", "text": "Crew"}]}]}]});
    let comment = |id: &str, author: &str| {
        json!({"id": id, "author": {"accountId": author, "displayName": "Someone"}, "body": tasks,
            "created": "2026-01-05T10:00:00.000+0000", "updated": "2026-01-05T10:00:00.000+0000"})
    };
    let all = [comment("5", "70121:sam"), comment("6", "kim")];
    let fields = json!({"description": tasks, "comment": {"comments": all}});
    let mut app = open(cx, fields, form());
    // Those of someone else's comment are only a picture.
    assert_eq!(labels(&mut app, Role::CheckBox).len(), 4);
    let press_box = |app: &mut TestApp, name: &str, at: usize| {
        app.window(|window, cx| {
            let all = window.find_all_by_label(name).into_iter();
            let mut all = all.filter(|it| it.role() == Some(Role::CheckBox));
            let at = all.nth(at).unwrap().bounds().center();
            window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
        });
        app.settle();
    };
    press_box(&mut app, "Boat", 0);
    assert!(!is_editing(&mut app));
    let (from, to) = described(&mut app);
    assert_eq!(from, tasks);
    let mut expected = tasks.clone();
    expected["content"][0]["content"][0]["attrs"]["state"] = json!("DONE");
    assert_eq!(to, expected);

    press_box(&mut app, "Crew", 1);
    assert!(!is_on_screen(&mut app, "save-comment"));
    let Change::EditComment { id, to, .. } = saved(&mut app) else {
        panic!()
    };
    assert_eq!(id, "5");
    let state = &to["content"][0]["content"][1]["attrs"]["state"];
    assert_eq!(state, "TODO");
    // Twice is back where it was, so there is nothing to send.
    press_box(&mut app, "Boat", 0);
    press_box(&mut app, "Boat", 0);
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn summary(cx: &mut TestAppContext) {
    let mut app = open(cx, json!({"summary": "Boat"}), form());
    let to = |app: &mut TestApp| match saved(app) {
        Change::Field { field, to, .. } if field == "summary" => to,
        change => panic!("{change:?}"),
    };
    let edit = |app: &mut TestApp| {
        app.click("change-summary");
        wait(app);
        assert!(is_on_screen(app, "edit-summary"));
    };
    let top = |app: &mut TestApp| {
        app.window(|_, _| {});
        app.window(|window, _| window.find("status").bounds().top())
    };
    let before = top(&mut app);
    edit(&mut app);
    // Nothing below it moves.
    assert_eq!(top(&mut app), before);
    type_text(&mut app, " trip");
    press(&mut app, "enter");
    assert!(!is_on_screen(&mut app, "edit-summary") && has(&mut app, "Boat trip"));
    assert_eq!(to(&mut app), "Boat trip");
    edit(&mut app);
    type_text(&mut app, "x");
    press(&mut app, "escape");
    assert!(edits(&mut app).is_empty() && is_on_screen(&mut app, "panel"));

    edit(&mut app);
    app.window(|_, cx| {
        let lines = gpui_kit::ClipboardItem::new_string("one\ntwo".into());
        cx.write_to_clipboard(lines);
    });
    type_text(&mut app, " ");
    press(&mut app, "secondary-v");
    press(&mut app, "tab");
    assert_eq!(to(&mut app), "Boat one two");

    edit(&mut app);
    press(&mut app, "secondary-a");
    type_text(&mut app, &"x".repeat(229));
    assert!(!is_on_screen(&mut app, "summary-count"));
    type_text(&mut app, "x");
    assert!(has(&mut app, "230 of 255 characters"));
    type_text(&mut app, &"x".repeat(26));
    press(&mut app, "enter");
    assert!(has(&mut app, "Use at most 255 characters"));
    assert!(edits(&mut app).is_empty());
    press(&mut app, "backspace");
    press(&mut app, "enter");
    assert_eq!(to(&mut app).as_str().unwrap().len(), 255);

    edit(&mut app);
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    press(&mut app, "enter");
    assert!(has(&mut app, "Fill this in") && edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn picture_from_elsewhere(cx: &mut TestAppContext) {
    let picture = json!({"type": "doc", "version": 1, "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "See"}]}, {"type": "mediaSingle",
        "attrs": {"layout": "center"}, "content": [{"type": "media", "attrs":
            {"type": "file", "id": "m1", "collection": "", "alt": "boat.png"}}]}]});
    let mut app = open(cx, json!({"description": picture}), form());
    store(&mut app, |store| {
        store.save_work_items(&[item(2, TO_DO, json!({}))]).unwrap()
    });
    news(&mut app, changed(&[2]));
    press(&mut app, "e");
    press(&mut app, "secondary-a");
    press(&mut app, "secondary-c");
    press(&mut app, "escape");
    app.click("card-AB-2");
    app.wait(REST);
    press(&mut app, "e");
    press(&mut app, "secondary-v");
    app.click("save-description");
    let (_, to) = described(&mut app);
    assert!(!to.to_string().contains("media"), "{to}");
    assert_eq!(adf::plain(&to), "See boat.png");
}

/// The app's own shortcuts don't reach what the editor opens.
#[gpui_kit::test]
fn popup_keeps_its_keys(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    for insert in ["/date", "/status"] {
        press(&mut app, "e");
        type_text(&mut app, " ");
        type_text(&mut app, insert);
        press(&mut app, "enter");
        assert!(is_on_screen(&mut app, "popup"), "{insert}");
        press(&mut app, "i");
        assert!(edits(&mut app).is_empty(), "{insert}");
        press(&mut app, "escape");
        assert!(!is_on_screen(&mut app, "popup"), "{insert}");
        assert!(is_editing(&mut app) && !has(&mut app, "Discard your changes?"));
        press(&mut app, "escape");
        app.click("ok");
    }
}

/// A summary that can't be saved stays, whatever someone opens next.
#[gpui_kit::test]
fn wrong_summary_stays(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    app.click("change-summary");
    wait(&mut app);
    type_text(&mut app, &"x".repeat(256));
    app.click("description-text");
    wait(&mut app);
    assert!(is_on_screen(&mut app, "edit-summary") && !is_editing(&mut app));
    assert!(has(&mut app, "Use at most 255 characters"));
}

/// Jira refuses an own change while someone goes on from it. Nobody else changed anything.
#[gpui_kit::test]
fn refused_while_writing(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    press(&mut app, "e");
    type_text(&mut app, " two");
    press(&mut app, "secondary-enter");
    press(&mut app, "e");
    type_text(&mut app, " three");
    let id = edits(&mut app)[0].id;
    store(&mut app, |store| {
        let reason = "No".into();
        let state = jirst_core::edits::EditState::Refused { reason };
        store.set_edit_state(id, state, false, None).unwrap();
    });
    news(&mut app, changed(&[1]));
    assert_eq!(shown(&mut app), "One");
    assert!(!is_on_screen(&mut app, "description-changed"));
    press(&mut app, "secondary-enter");
    let last = edits(&mut app).pop().unwrap().change;
    let Change::Field { from, to, .. } = last else {
        panic!("{last:?}")
    };
    assert_eq!(
        (from, adf::plain(&to)),
        (text("One"), "One two three".into())
    );
}

/// "Try again" on an own change that was refused, while someone writes. Nobody else did that.
#[gpui_kit::test]
fn sent_again_while_writing(cx: &mut TestAppContext) {
    sent_again(cx, true);
}

#[gpui_kit::test]
fn sent_again_before_writing(cx: &mut TestAppContext) {
    sent_again(cx, false);
}

fn sent_again(cx: &mut TestAppContext, types: bool) {
    let mut app = with_text(cx, "One");
    press(&mut app, "e");
    type_text(&mut app, " two");
    press(&mut app, "secondary-enter");
    let id = edits(&mut app)[0].id;
    store(&mut app, |store| {
        let reason = "No".into();
        let state = jirst_core::edits::EditState::Refused { reason };
        store.set_edit_state(id, state, false, None).unwrap();
    });
    news(&mut app, changed(&[1]));
    press(&mut app, "e");
    if types {
        type_text(&mut app, " three");
    }
    store(&mut app, |store| store.retry_edit(id, None).unwrap());
    news(&mut app, changed(&[1]));
    assert!(!is_on_screen(&mut app, "description-changed"));
    // What it goes over is still there to see, also after more news.
    news(&mut app, changed(&[1]));
    assert_eq!(is_on_screen(&mut app, "description-sent-again"), types);
    let now = if types { "One three" } else { "One two" };
    assert_eq!(written(&mut app).as_deref(), Some(now));
    press(&mut app, "secondary-enter");
    assert_eq!(shown(&mut app), now);
}

/// The text in the editor is the one that Jira refused, and that goes again.
#[gpui_kit::test]
fn refused_and_sent_again_while_open(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    press(&mut app, "e");
    type_text(&mut app, " two");
    press(&mut app, "secondary-enter");
    let id = edits(&mut app)[0].id;
    press(&mut app, "e");
    store(&mut app, |store| {
        let reason = "No".into();
        let state = jirst_core::edits::EditState::Refused { reason };
        store.set_edit_state(id, state, false, None).unwrap();
    });
    news(&mut app, changed(&[1]));
    assert_eq!(written(&mut app).as_deref(), Some("One two"));
    store(&mut app, |store| store.retry_edit(id, None).unwrap());
    news(&mut app, changed(&[1]));
    assert!(!is_on_screen(&mut app, "description-sent-again"));
    assert!(!is_on_screen(&mut app, "description-changed"));
    assert_eq!(written(&mut app).as_deref(), Some("One two"));
}

/// The caret goes to the letter that was clicked, and the text stays where it is.
#[gpui_kit::test]
fn starts_where_you_click(cx: &mut TestAppContext) {
    let words = "All boats leave the harbour at noon, and the last one is back by six. ";
    let markdown = format!("{}\n\n## Boats\n\n- One\n- Two\n\nThe end", words.repeat(3));
    let mut app = with_text(cx, &markdown);
    // Low enough that the panel scrolls, or there is no room to keep the text in place.
    let window = gpui_kit::VisualTestContext::from_window(app.handle, app.cx);
    window.simulate_resize(gpui_kit::size(px(1200.), px(560.)));
    app.settle();
    app.window(|_, _| {});
    let text = app.window(|window, _| window.find("description-text").bounds());
    // In the first row, in a list, and past the end of the last line.
    let last = text.size.height - px(8.);
    for at in [
        gpui_kit::point(px(90.), px(8.)),
        gpui_kit::point(px(40.), last - px(38.)),
        gpui_kit::point(px(300.), last),
    ] {
        let at = text.origin + at;
        app.window(|window, cx| {
            window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
            window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
        });
        for _ in 0..5 {
            app.window(|_, _| {});
        }
        let panel = panel(&mut app);
        let caret = app.cx.read(|cx| panel.read(cx).caret(cx)).unwrap();
        let y = scroll(&mut app);
        assert!(
            (caret.center().y - at.y).abs() < px(12.),
            "{caret:?} {at:?} {text:?} {y:?}"
        );
        if at.x < text.left() + px(200.) {
            assert!((caret.left() - at.x).abs() < px(8.), "{caret:?} {at:?}");
        }
        press(&mut app, "escape");
        app.window(|_, _| {});
        // The text is back where it was.
        let now = app.window(|window, _| window.find("description-text").bounds());
        assert_eq!(now, text);
    }
}

/// The buttons that don't fit are behind the "+".
#[gpui_kit::test]
fn buttons_in_one_row(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    press(&mut app, "e");
    for _ in 0..3 {
        app.window(|_, _| {});
    }
    let bar = app.window(|window, _| window.find("toolbar").bounds());
    let ends =
        app.window(|window, _| ["text-style", "bold", "insert"].map(|id| window.find(id).bounds()));
    assert!(bar.size.height < px(40.), "{bar:?} {ends:?}");
    assert!(is_on_screen(&mut app, "bold") && !is_on_screen(&mut app, "emoji"));
    app.click("insert");
    assert!(has(&mut app, "Emoji"));
}

/// Once Jira has your change, putting the old text back is a change by someone else.
#[gpui_kit::test]
fn put_back_while_writing(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    press(&mut app, "e");
    type_text(&mut app, " two");
    press(&mut app, "secondary-enter");
    press(&mut app, "e");
    type_text(&mut app, " three");
    let id = edits(&mut app)[0].id;
    store(&mut app, |store| assert!(store.discard_edit(id).unwrap()));
    arrives(&mut app, json!({"description": text("One two")}));
    assert!(!is_on_screen(&mut app, "description-changed"));
    arrives(&mut app, json!({"description": text("One")}));
    assert!(is_on_screen(&mut app, "description-changed"));
    press(&mut app, "secondary-enter");
    // So it becomes a conflict.
    assert_eq!(described(&mut app).0, text("One two"));
}

/// Without the right to change the description, a draft can still be copied and removed.
#[gpui_kit::test]
fn draft_without_permission(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One");
    press(&mut app, "e");
    type_text(&mut app, " two");
    app.click("close-panel");
    app.restart();
    asks(&mut app, Some(Ok(form()[..1].to_vec())));
    show(&mut app);
    assert!(!is_on_screen(&mut app, "keep-editing"));
    app.click("copy-draft");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.as_deref(), Some("One two"));
    app.click("discard-draft");
    app.click("ok");
    assert!(!is_on_screen(&mut app, "unsaved-description"));
}

/// A line of a text that is longer than its box, where the caret goes.
#[gpui_kit::test]
fn opens_where_the_text_ends(cx: &mut TestAppContext) {
    // Each takes a few rows, which the list doesn't know before it draws them.
    let words = "All boats leave the harbour at noon. ".repeat(6);
    let long: Vec<_> = (0..40).map(|at| format!("{at} {words}")).collect();
    let mut app = with_text(cx, &long.join("\n\n"));
    press(&mut app, "e");
    for _ in 0..4 {
        app.window(|_, _| {});
    }
    let editor = panel(&mut app);
    let is_seen = app.cx.read(|cx| editor.read(cx).sees_caret(cx));
    assert_eq!(is_seen, Some(true));
}

/// A long line that wraps takes the room that it needs.
#[gpui_kit::test]
fn grows_with_its_text(cx: &mut TestAppContext) {
    let long = "All boats leave the harbour at noon. ".repeat(6);
    let mut app = open(
        cx,
        json!({"summary": long, "description": text("One")}),
        form(),
    );
    let height = |app: &mut TestApp, id: &'static str| {
        for _ in 0..4 {
            app.window(|_, _| {});
        }
        app.window(|window, _| window.find(id).bounds().size.height)
    };
    let before = height(&mut app, "summary");
    app.click("change-summary");
    assert_eq!(height(&mut app, "summary"), before);
    press(&mut app, "escape");
    press(&mut app, "e");
    let before = height(&mut app, "write-description");
    type_text(&mut app, &long.repeat(2));
    let after = height(&mut app, "write-description");
    assert!(after > before + px(100.), "{before} {after}");
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    assert_eq!(height(&mut app, "write-description"), before);
}

fn shared(words: &str) -> Value {
    json!({"type": "doc", "version": 1, "content": [{"type": "bodiedSyncBlock",
        "attrs": {"resourceId": "s", "localId": "l"}, "content": text(words)["content"]}]})
}

fn with_copy<'a>(cx: &'a mut TestAppContext) -> TestApp<'a> {
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "x/7/s", "localId": "m"}});
    let copy = json!({"type": "doc", "version": 1, "content": [copy]});
    let mut app = open(cx, json!({"description": copy}), form());
    save_source(&mut app, "Bring a ladder", 1);
    app
}

fn save_source(app: &mut TestApp, words: &str, seconds: i64) {
    let mut source = item(2, TO_DO, json!({"description": shared(words)}));
    source.updated = Utc::now() + TimeDelta::seconds(seconds);
    store(app, |store| store.save_work_items(&[source]).unwrap());
    news(app, changed(&[2]));
}

/// The words of the source that the panel shows.
fn in_the_copy(app: &mut TestApp) -> Option<String> {
    let panel = panel(app);
    app.window(|_, _| {});
    app.cx.read(|cx| {
        let around = panel.read(cx).open.as_ref()?.around.clone();
        let source = (around.synced)("x/7/s")?;
        Some(format!("{}: {}", source.key, adf::plain(&source.document)))
    })
}

#[gpui_kit::test]
fn copy_of_a_synced_block(cx: &mut TestAppContext) {
    let mut app = with_copy(cx);
    assert_eq!(
        in_the_copy(&mut app).as_deref(),
        Some("AB-2: Bring a ladder")
    );
    save_source(&mut app, "Bring two ladders", 5);
    assert_eq!(
        in_the_copy(&mut app).as_deref(),
        Some("AB-2: Bring two ladders")
    );
    // As text it doesn't follow the source any more.
    press(&mut app, "e");
    press(&mut app, "secondary-a");
    press(&mut app, "enter");
    app.click("unsync");
    assert_eq!(written(&mut app).as_deref(), Some("Bring two ladders"));
    press(&mut app, "secondary-enter");
    let (from, to) = described(&mut app);
    assert!(from.to_string().contains("syncBlock"));
    assert!(adf::same(&to, &text("Bring two ladders")));
}

#[gpui_kit::test]
fn change_opens_the_browser(cx: &mut TestAppContext) {
    let mut app = with_copy(cx);
    press(&mut app, "e");
    press(&mut app, "secondary-a");
    press(&mut app, "enter");
    app.click("edit-synced");
    let site = session().credentials.site.to_string();
    assert_eq!(app.cx.opened_url(), Some(format!("{site}/browse/AB-2")));
    press(&mut app, "secondary-a");
    press(&mut app, "delete");
    type_text(&mut app, "/sync");
    press(&mut app, "enter");
    assert_eq!(written(&mut app).as_deref(), Some(""));
    assert_eq!(app.cx.opened_url(), Some(format!("{site}/browse/AB-1")));
}

fn own_names(app: &mut TestApp) -> Vec<String> {
    let all = store(app, |store| store.templates().unwrap());
    all.into_iter().map(|it| it.name).collect()
}

#[gpui_kit::test]
fn own_template(cx: &mut TestAppContext) {
    let mut app = with_text(cx, "One **two**");
    app.click("description-text");
    // The caret goes to where the click was once the editor is drawn.
    for _ in 0..3 {
        app.window(|_, _| {});
    }
    press(&mut app, "secondary-a");
    app.window(|_, _| {});
    app.click("insert");
    // The last one. In a narrow panel the menu has so much that it scrolls.
    press(&mut app, "up");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Name for a template of the selection"));
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Give it a name"));
    assert_eq!(own_names(&mut app), Vec::<String>::new());
    type_text(&mut app, "Greeting");
    press(&mut app, "enter");
    assert_eq!(own_names(&mut app), ["Greeting"]);
    assert_eq!(written(&mut app).as_deref(), Some("One **two**"));

    press(&mut app, "secondary-a");
    press(&mut app, "delete");
    type_text(&mut app, "/greet");
    press(&mut app, "enter");
    assert_eq!(written(&mut app).as_deref(), Some("One **two**"));

    type_text(&mut app, " /templates");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Only you see your own templates"));
    app.click("rename-template");
    // Escape stops the name, and not the list.
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "templates"));
    app.click("rename-template");
    press(&mut app, "secondary-a");
    type_text(&mut app, "Hello");
    press(&mut app, "enter");
    assert_eq!(own_names(&mut app), ["Hello"]);
    app.click("delete-template");
    assert_eq!(own_names(&mut app), Vec::<String>::new());
    app.click("undo-delete-template");
    assert_eq!(own_names(&mut app), ["Hello"]);

    // Every one that was deleted comes back, and a click on another one keeps a typed name.
    press(&mut app, "escape");
    app.click("insert");
    press(&mut app, "up");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Name for a template of the whole text"));
    type_text(&mut app, "Second");
    press(&mut app, "enter");
    type_text(&mut app, " /templates");
    press(&mut app, "enter");
    app.click("rename-template");
    press(&mut app, "secondary-a");
    type_text(&mut app, "First");
    click_label(&mut app, "Second");
    assert_eq!(own_names(&mut app), ["First", "Second"]);
    app.click("delete-template");
    click_label(&mut app, "First");
    app.click("delete-template");
    assert_eq!(own_names(&mut app), Vec::<String>::new());
    app.click("undo-delete-template");
    app.click("undo-delete-template");
    assert_eq!(own_names(&mut app), ["First", "Second"]);
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "templates"));

    // Ones that can't be read aren't written over.
    store(&mut app, |store| {
        store.set_setting("app.templates", "{").unwrap()
    });
    app.click("insert");
    press(&mut app, "up");
    press(&mut app, "enter");
    type_text(&mut app, "More");
    press(&mut app, "enter");
    let kept = store(&mut app, |store| store.setting("app.templates").unwrap());
    assert_eq!(kept.as_deref(), Some("{"));
    press(&mut app, "escape");
    type_text(&mut app, " /templates");
    press(&mut app, "enter");
    assert!(has_label(&mut app, "Jirst can't read your own templates"));
}
