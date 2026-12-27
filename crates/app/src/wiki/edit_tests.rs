//! Editing a page on the screen. There is no sync here: what other people do is put in the copy, as
//! sync would. What goes over the line is tested with the editing itself, in the core.

use std::time::{Duration, Instant};

use gpui_kit::{
    Context, Entity, Pixels, TestAppContext,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    adf,
    wiki::{
        Content, Life, Text, WikiEvent,
        edits::{Why, WikiState},
    },
};
use serde_json::{Value, json};

use super::{
    edit::{EditPage, Shows},
    page_tests::{
        click_id, content, count, go, heading, line, long, on_page, open, publish, resize, says,
        scroll_to, settle, side, text, version, wiki, with,
    },
};
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press, type_text},
    testing::TestApp,
};

const SECOND: Duration = Duration::from_millis(1100);

pub(super) fn editor(app: &mut TestApp) -> Entity<EditPage> {
    on_page(app, |page, _| page.editor.clone()).expect("the editor is open")
}

pub(super) fn is_editing(app: &mut TestApp) -> bool {
    on_page(app, |page, _| page.editor.is_some())
}

pub(super) fn in_editor<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut EditPage, &mut Context<EditPage>) -> R,
) -> R {
    let editor = editor(app);
    app.window(|_, cx| editor.update(cx, act))
}

/// What the editor has, as plain text.
pub(super) fn words(app: &mut TestApp) -> String {
    in_editor(app, |it, cx| {
        adf::plain(&it.text.read(cx).document().unwrap_or_default())
    })
}

/// What a page has that isn't published, as its layers from the bottom up.
pub(super) fn layers(app: &mut TestApp, id: u64) -> Vec<Text> {
    let mut all = Vec::new();
    wiki(app, |store| {
        all = store
            .layers(id)
            .unwrap()
            .into_iter()
            .map(|it| it.text)
            .collect();
    });
    all
}

/// Work in the background goes over another thread and a file.
pub(super) fn stored(app: &mut TestApp) {
    app.wait(SECOND);
    settle(app);
}

/// Where the line with these words is in the window.
fn top_of(app: &mut TestApp, block: usize) -> Pixels {
    match is_editing(app) {
        true => in_editor(app, |it, cx| it.text.read(cx).top_of(block).unwrap()),
        false => on_page(app, |page, cx| {
            let list = page.reader.read(cx).list().clone();
            list.bounds_for_item(block + 1).unwrap().top()
        }),
    }
}

fn start(app: &mut TestApp, id: u64) {
    go(app, id);
    press(app, "e");
    settle(app);
    assert!(is_editing(app));
}

#[gpui_kit::test]
fn where_i_was(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        // Of different heights, so that a guess is wrong.
        let blocks = (0..300).map(|at| match at % 7 {
            0 => heading(&format!("Part {at}")),
            3 => line(&"many words ".repeat(60)),
            _ => line(&format!("Line {at}")),
        });
        let text = text("Long page", blocks.collect(), 1);
        store.put_text(2, &text).unwrap();
    });
    go(&mut app, 2);
    scroll_to(&mut app, 200);
    settle(&mut app);
    // The toolbar covers the first line or two.
    let block = 203;
    let before = top_of(&mut app, block);
    press(&mut app, "e");
    settle(&mut app);
    let editing = top_of(&mut app, block);
    assert!(
        (editing - before).abs() < gpui_kit::px(1.),
        "{before} {editing}"
    );
    // And back again.
    click_id(&mut app, "close-editor");
    app.peek(|_, _| {});
    settle(&mut app);
    assert!(!is_editing(&mut app));
    let after = top_of(&mut app, block);
    assert!(
        (after - before).abs() < gpui_kit::px(1.),
        "{before} {after}"
    );
}

/// Publishing gives the page another text, and it stays in its place too.
#[gpui_kit::test]
fn where_i_was_after_publishing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 2);
    in_editor(&mut app, |it, cx| {
        it.text.update(cx, |text, cx| {
            text.put(40, gpui_kit::px(300.), cx);
            text.stand_at(40, cx);
        });
    });
    settle(&mut app);
    type_text(&mut app, "New ");
    let before = top_of(&mut app, 42);
    press(&mut app, "secondary-enter");
    app.peek(|_, _| {});
    settle(&mut app);
    assert!(!is_editing(&mut app));
    let after = top_of(&mut app, 42);
    assert!(
        (after - before).abs() < gpui_kit::px(1.),
        "{before} {after}"
    );
}

/// The note about the draft is above the title.
#[gpui_kit::test]
fn draft_shows_at_the_top(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 2);
    type_text(&mut app, "New ");
    click_id(&mut app, "close-editor");
    app.peek(|_, _| {});
    settle(&mut app);
    let (note, page) = app.window(|window, _| {
        let note = window.find("draft-note").bounds();
        (note, window.find("content-2").bounds())
    });
    assert!(note.top() >= page.top(), "{note:?} {page:?}");
}

#[gpui_kit::test]
fn the_top_stays_too(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let before = top_of(&mut app, 0);
    press(&mut app, "e");
    settle(&mut app);
    let editing = top_of(&mut app, 0);
    assert!(
        (editing - before).abs() < gpui_kit::px(2.),
        "{before} {editing}"
    );
}

#[gpui_kit::test]
fn draft_is_stored(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    assert!(layers(&mut app, 4).is_empty());
    type_text(&mut app, "New ");
    assert!(layers(&mut app, 4).is_empty());
    stored(&mut app);
    let all = layers(&mut app, 4);
    assert_eq!(adf::plain(&all[0].doc).trim(), "New Short");
    assert!(is_on_screen(&mut app, "draft-state"));
    // Close keeps it, and the page says so and shows what others see.
    type_text(&mut app, "er ");
    click_id(&mut app, "close-editor");
    assert!(!is_editing(&mut app));
    assert!(is_on_screen(&mut app, "draft-note"));
    let all = layers(&mut app, 4);
    assert_eq!(adf::plain(&all[0].doc).trim(), "New er Short");
    // Going on has all of it.
    click_id(&mut app, "edit-draft");
    assert_eq!(words(&mut app).trim(), "New er Short");
}

/// Nobody closed anything: the window is just gone.
#[gpui_kit::test]
fn closing_the_window_stores(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "Last words ");
    app.restart();
    go(&mut app, 4);
    assert!(is_on_screen(&mut app, "draft-note"));
    let all = layers(&mut app, 4);
    assert_eq!(adf::plain(&all[0].doc).trim(), "Last words Short");
}

#[gpui_kit::test]
fn nothing_typed(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    click_id(&mut app, "close-editor");
    assert!(!is_editing(&mut app));
    assert!(layers(&mut app, 4).is_empty());
    assert!(!is_on_screen(&mut app, "draft-note"));
    // Publishing nothing says so, and is done too.
    press(&mut app, "e");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    assert!(on_page(&mut app, |page, _| page.publish.is_none()));
}

#[gpui_kit::test]
fn publish_shows_at_once(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "New ");
    // Without waiting for the draft.
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    let shown = on_page(&mut app, |page, cx| page.reader.read(cx).blocks().clone());
    let is_new = |it: &adf::Block| {
        matches!(it, adf::Block::Paragraph { text, .. }
            if matches!(&text[..], [adf::Inline::Text { text, .. }] if text == "New Short"))
    };
    assert!(shown.iter().any(is_new));
    let state = on_page(&mut app, |page, _| page.publish.clone().unwrap().state);
    assert!(state == WikiState::Waiting);
    assert!(is_on_screen(&mut app, "publish-state"));
    assert!(!is_on_screen(&mut app, "page-changed"));
    assert!(!is_on_screen(&mut app, "draft-note"));
}

#[gpui_kit::test]
fn publish_with_a_comment(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "New ");
    press(&mut app, "secondary-shift-enter");
    settle(&mut app);
    type_text(&mut app, "Shorter");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    let edit = on_page(&mut app, |page, _| page.publish.clone().unwrap());
    assert!(edit.data.to_string().contains("Shorter"));
}

#[gpui_kit::test]
fn publish_then_type(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    scroll_to(&mut app, 40);
    settle(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "One ");
    let before = top_of(&mut app, 40);
    let editor = editor(&mut app);
    app.window(|window, cx| {
        let how = super::edit::How {
            stays: true,
            ..Default::default()
        };
        editor.update(cx, |it, cx| it.publish(how, window, cx));
    });
    // It is still on its way to the copy.
    app.window(|window, cx| window.input("two ", cx));
    assert!(layers(&mut app, 2).is_empty());
    settle(&mut app);
    assert_eq!(top_of(&mut app, 40), before);
    stored(&mut app);
    assert!(words(&mut app).contains("One two Line 40"));
    // The first one waits to go out, and the second one is a draft.
    assert_eq!(layers(&mut app, 2).len(), 2);
}

/// Someone else publishes the page with `Below it` and this text.
fn theirs(app: &mut TestApp, blocks: Vec<Value>, number: u64) {
    wiki(app, |store| {
        let new = Content {
            version: Some(version(number)),
            changed_by: Some("sam".into()),
            ..content(4, "Below it")
        };
        store.put_content(&[new]).unwrap();
        store
            .put_text(4, &text("Below it", blocks, number))
            .unwrap();
    });
    says(app, WikiEvent::Changed(vec![4]));
    settle(app);
}

#[gpui_kit::test]
fn theirs_comes_in(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "Hal");
    theirs(
        &mut app,
        vec![line("Of Sam"), line("Short"), line("More of Sam")],
        2,
    );
    stored(&mut app);
    // The caret is still in its word.
    type_text(&mut app, "f ");
    let words = words(&mut app);
    assert!(words.contains("Half Short"), "{words}");
    assert!(words.contains("Of Sam") && words.contains("More of Sam"));
    assert!(is_on_screen(&mut app, "news"));
    // Undo takes out what I typed since, and nothing of Sam.
    press(&mut app, "secondary-z");
    press(&mut app, "secondary-z");
    let words = self::words(&mut app);
    assert!(words.contains("Of Sam") && words.contains("More of Sam"));

    click_id(&mut app, "show-news");
    let shows = in_editor(&mut app, |it, _| matches!(it.shows, Shows::Changes(_)));
    assert!(shows);
    click_id(&mut app, "preview");
    click_id(&mut app, "close-news");
    assert!(!is_on_screen(&mut app, "news"));
}

#[gpui_kit::test]
fn both_the_same_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    press(&mut app, "secondary-a");
    type_text(&mut app, "My words");
    stored(&mut app);
    theirs(&mut app, vec![line("Words of Sam")], 2);
    stored(&mut app);
    assert!(is_on_screen(&mut app, "conflict"));
    assert_eq!(words(&mut app).trim(), "My words");
    // Typing goes on meanwhile.
    type_text(&mut app, " and more");
    stored(&mut app);
    // It says so too when the editor opens again.
    click_id(&mut app, "close-editor");
    start(&mut app, 4);
    assert!(is_on_screen(&mut app, "conflict"));
    press(&mut app, "secondary-a");
    press(&mut app, "right");
    // The question has the last letters, although they aren't stored yet.
    app.window(|window, cx| window.input("!", cx));
    app.window(|window, cx| window.press("secondary-enter", cx));
    settle(&mut app);
    let kept = adf::plain(&layers(&mut app, 4).last().unwrap().doc);
    assert_eq!(kept.trim(), "My words and more!");
    click_label(&mut app, "Not now");
    settle(&mut app);
    // Publishing asks first, and nothing goes out.
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(is_editing(&mut app));
    assert!(on_page(&mut app, |page, _| page.publish.is_none()));
    assert!(is_on_screen(&mut app, "questions"));
    assert!(has_label(&mut app, "The text: Keep both"));
    click_id(&mut app, ("keep-both", 0_usize));
    click_id(&mut app, "use-answers");
    assert!(!is_on_screen(&mut app, "conflict"));
    let both = words(&mut app);
    assert!(
        both.contains("My words and more") && both.contains("Words of Sam"),
        "{both}"
    );
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    assert!(on_page(&mut app, |page, _| page.publish.is_some()));
}

#[gpui_kit::test]
fn discard_and_undo(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "Wrong ");
    let discard = |app: &mut TestApp| {
        let editor = editor(app);
        app.window(|window, cx| editor.update(cx, |it, cx| it.ask_discard(window, cx)));
        settle(app);
    };
    discard(&mut app);
    // A little work goes without a question.
    assert!(!is_editing(&mut app));
    assert!(layers(&mut app, 4).is_empty());
    app.wait(Duration::from_secs(8));
    assert!(is_on_screen(&mut app, "undo-discard"));
    click_id(&mut app, "undo-discard");
    assert!(is_on_screen(&mut app, "draft-note"));
    assert_eq!(
        adf::plain(&layers(&mut app, 4)[0].doc).trim(),
        "Wrong Short"
    );

    // More than that asks, and so does what was there before.
    click_id(&mut app, "edit-draft");
    discard(&mut app);
    assert!(is_editing(&mut app));
    click_id(&mut app, "ok");
    assert!(!is_editing(&mut app));
    assert!(!is_on_screen(&mut app, "draft-note"));
    app.wait(Duration::from_secs(11));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "undo-discard"));
}

#[gpui_kit::test]
fn much_work_asks(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "First ");
    app.wait(Duration::from_secs(61));
    type_text(&mut app, "second ");
    let editor = editor(&mut app);
    app.window(|window, cx| editor.update(cx, |it, cx| it.ask_discard(window, cx)));
    settle(&mut app);
    assert!(is_editing(&mut app));
    click_label(&mut app, "Keep them");
    settle(&mut app);
    assert!(words(&mut app).contains("First second"));
}

#[gpui_kit::test]
fn cannot_edit(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let read_only = Content {
            operations: Some(vec!["read".into()]),
            ..content(5, "Only to read")
        };
        let archived = Content {
            status: Life::Archived,
            ..content(6, "Old")
        };
        store.put_content(&[read_only, archived]).unwrap();
        for id in [5, 6] {
            store
                .put_text(id, &text("One", vec![line("Text")], 1))
                .unwrap();
        }
    });
    go(&mut app, 5);
    press(&mut app, "e");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    assert!(has_label(
        &mut app,
        "You can read this page, but not edit it"
    ));
    go(&mut app, 6);
    assert!(!is_on_screen(&mut app, "edit-page-button"));
}

#[gpui_kit::test]
fn title_is_a_field(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    click_label(&mut app, "Title");
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    // Without one it can't go.
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(is_editing(&mut app));
    assert!(is_on_screen(&mut app, "title-problem"));
    type_text(&mut app, "Another name");
    assert!(!is_on_screen(&mut app, "title-problem"));
    // Enter goes to the text, and doesn't publish.
    press(&mut app, "enter");
    assert!(is_editing(&mut app));
    type_text(&mut app, "In the text ");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    let title = on_page(&mut app, |page, _| page.shown_title().unwrap());
    assert_eq!(title, "Another name");
}

#[gpui_kit::test]
fn comment_loses_its_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let words = json!({"type": "paragraph", "content": [{"type": "text", "text": "Remarkable",
            "marks": [{"type": "annotation",
                "attrs": {"id": "m1", "annotationType": "inlineComment"}}]}]});
        store
            .put_text(4, &text("Below it", vec![words], 1))
            .unwrap();
        let comment = jirst_core::wiki::Comment {
            id: 90,
            page: 4,
            parent: None,
            by: Some("kim".into()),
            at: super::page_tests::at(1),
            version: version(1),
            doc: json!({"type": "doc", "version": 1, "content": []}),
            likes: None,
            liked: None,
            about: Some(jirst_core::wiki::About {
                mark: "m1".into(),
                words: "Remarkable".into(),
                resolved: false,
                by: None,
                at: None,
            }),
        };
        store.put_comments(&[comment]).unwrap();
    });
    start(&mut app, 4);
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    settle(&mut app);
    assert!(has_label(&mut app, "The comment of Kim loses its place"));
    click_id(&mut app, "undo-lost");
    assert!(!is_on_screen(&mut app, "comment-lost"));
    assert!(words(&mut app).contains("Remarkable"));

    // One that I hear about from sync, and then mine: both are in the line.
    says(&mut app, WikiEvent::CommentsLost(4, vec!["m2".into()]));
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    settle(&mut app);
    let marks = |app: &mut TestApp| in_editor(app, |it, _| it.lost.as_ref().map(|it| it.count()));
    assert_eq!(marks(&mut app), Some(2));
    // Undo brings back what I did, and the other one stays.
    click_id(&mut app, "undo-lost");
    assert_eq!(marks(&mut app), Some(1));
    assert!(!is_on_screen(&mut app, "undo-lost"));
}

#[gpui_kit::test]
fn preview_and_back(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let macro_of = json!({"type": "extension", "attrs": {"extensionType": "x",
            "extensionKey": "unknown-thing", "parameters": {}}});
        let blocks = vec![line("Short"), macro_of];
        store.put_text(4, &text("Below it", blocks, 1)).unwrap();
    });
    start(&mut app, 4);
    type_text(&mut app, "New ");
    click_id(&mut app, "preview");
    let is_preview = in_editor(&mut app, |it, _| matches!(it.shows, Shows::Preview(_)));
    assert!(is_preview);
    assert!(is_on_screen(&mut app, "preview-title"));
    // What Jirst can't show has its place there too.
    let name = "Open in browser: unknown-thing";
    assert!(app.window(|window, _| window.within("edit-page").try_find_by_label(name).is_some()));
    click_id(&mut app, "preview");
    // The keyboard is in the text again.
    type_text(&mut app, "words ");
    assert!(words(&mut app).contains("New words Short"));
    // The key for "Edit" goes back too.
    click_id(&mut app, "preview");
    press(&mut app, "e");
    type_text(&mut app, "again ");
    assert!(words(&mut app).contains("New words again Short"));
    stored(&mut app);
    let kept = layers(&mut app, 4)[0].doc.to_string();
    assert!(kept.contains("unknown-thing"));
}

/// A table of contents in the preview has the headings of my text.
#[gpui_kit::test]
fn contents_in_the_preview(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let contents = json!({"type": "extension", "attrs": {
            "extensionType": "com.atlassian.confluence.macro.core", "extensionKey": "toc",
            "localId": "t", "parameters": {"macroParams": {}}}});
        let blocks = vec![heading("Goals"), contents, line("Text")];
        store.put_text(4, &text("Below it", blocks, 1)).unwrap();
    });
    start(&mut app, 4);
    type_text(&mut app, "New ");
    let count = |app: &mut TestApp, name: &str| {
        settle(app);
        app.window(|window, _| window.within("page").find_all_by_label(name).len())
    };
    click_id(&mut app, "preview");
    // The heading itself, and in the contents.
    assert!(count(&mut app, "New Goals") >= 2);
    assert_eq!(count(&mut app, "Goals"), 0);
    click_id(&mut app, "preview");
    click_id(&mut app, "close-editor");
    assert!(count(&mut app, "Goals") >= 2);
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let column = |words: &str| json!({"type": "layoutColumn", "attrs": {"width": 33.33}, "content": [line(words)]});
    let layout = json!({"type": "layoutSection",
        "content": [column("One"), column("Two"), column("Three")]});
    wiki(&mut app, |store| {
        store
            .put_text(4, &text("Below it", vec![layout], 1))
            .unwrap();
    });
    start(&mut app, 4);
    for at in 1..=3 {
        assert!(has_label(&mut app, &format!("Column {at} of 3")));
    }
    // Next to each other, and below each other without room.
    let lefts = |app: &mut TestApp| {
        app.window(|window, _| {
            [1, 2].map(|at| {
                let name = format!("Column {at} of 3");
                window.find_by_label(&name).bounds().left()
            })
        })
    };
    let [one, two] = lefts(&mut app);
    assert!(one < two);
    // A press beside the short text of a column goes into that column.
    app.window(|window, cx| {
        let column = window.find_by_label("Column 2 of 3").bounds();
        let at = gpui_kit::point(column.right() - gpui_kit::px(4.), column.center().y);
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    type_text(&mut app, "!");
    assert!(words(&mut app).contains("Two!"));
    resize(&mut app, 620., 800.);
    let [one, two] = lefts(&mut app);
    assert_eq!(one, two);
}

#[gpui_kit::test]
fn page_goes_away(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "Mine ");
    stored(&mut app);
    says(&mut app, WikiEvent::Gone(vec![4]));
    settle(&mut app);
    assert!(is_editing(&mut app));
    assert!(is_on_screen(&mut app, "page-gone"));
    assert!(words(&mut app).contains("Mine Short"));
}

#[gpui_kit::test]
fn one_editor_for_a_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "Main ");
    with(&mut app, |shell, window, cx| {
        shell.open_at_side(4, None, window, cx);
    });
    assert_eq!(side(&mut app), Some(4));
    with(&mut app, |shell, window, cx| {
        let page = shell.side_page().unwrap();
        window.defer(cx, move |window, cx| {
            page.update(cx, |page, cx| page.start_edit(window, cx));
        });
    });
    // The one on the main screen stored what it had, and the other goes on with it.
    assert!(!is_editing(&mut app));
    let there = with(&mut app, |shell, _, cx| {
        let editor = shell.side_page().unwrap().read(cx).editor.clone().unwrap();
        let text = editor.read(cx).text.read(cx).document().unwrap();
        adf::plain(&text)
    });
    assert_eq!(there.trim(), "Main Short");
    assert_eq!(count(&mut app, "edit-page"), 1);
}

#[gpui_kit::test]
fn nobody_loses_what_others_published(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    // While reading, everything about news works as before.
    scroll_to(&mut app, 20);
    publish(&mut app, long(90), 2);
    assert!(is_on_screen(&mut app, "page-changed"));
    // The editor starts from the newest text.
    press(&mut app, "e");
    settle(&mut app);
    assert!(words(&mut app).contains("Line 89"));
}

/// I published "New Short", and then sync found this.
fn after_publish(app: &mut TestApp, state: WikiState, browser: Option<Text>) {
    start(app, 4);
    type_text(app, "New ");
    press(app, "secondary-enter");
    settle(app);
    wiki(app, |store| {
        store.stand_in_answer(4, &state, browser).unwrap()
    });
    says(app, WikiEvent::Edits);
    settle(app);
    click_id(app, "publish-state");
}

/// Whether the keyboard is in the text of the page.
fn reads(app: &mut TestApp) -> bool {
    with(app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).focus(cx).is_focused(window)
    })
}

fn state(app: &mut TestApp) -> Option<WikiState> {
    settle(app);
    on_page(app, |page, _| page.publish.clone().map(|it| it.state))
}

#[gpui_kit::test]
fn changes_in_the_browser(cx: &mut TestAppContext) {
    let theirs = || text("Below it", vec![line("Short"), line("From the browser")], 1);
    let asks = WikiState::Asks;
    let mut app = open(cx);
    after_publish(&mut app, asks.clone(), Some(theirs()));
    // The two next to each other.
    assert!(is_on_screen(&mut app, "my-version"));
    assert!(is_on_screen(&mut app, "browser-version"));
    click_id(&mut app, "copy-theirs");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert!(copied.unwrap().contains("From the browser"));
    // That leaves the questions open.
    assert!(is_on_screen(&mut app, "questions"));
    click_id(&mut app, "use-answers");
    assert!(state(&mut app) == Some(WikiState::Waiting));
    let shown = adf::plain(&layers(&mut app, 4)[0].doc);
    assert!(
        shown.contains("New Short") && shown.contains("From the browser"),
        "{shown}"
    );
    // Or only mine.
    wiki(&mut app, |store| {
        store.stand_in_answer(4, &asks, Some(theirs())).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    click_id(&mut app, "publish-state");
    click_id(&mut app, "publish-mine");
    assert!(state(&mut app) == Some(WikiState::Waiting));
}

#[gpui_kit::test]
fn refused(cx: &mut TestAppContext) {
    let mut app = open(cx);
    after_publish(
        &mut app,
        WikiState::Refused(Why::Said("Too long".into())),
        None,
    );
    assert!(has_label(&mut app, "Too long. Your text is still here."));
    assert!(!is_on_screen(&mut app, "restore-and-publish"));
    click_id(&mut app, "copy-mine");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert!(copied.unwrap().contains("New Short"));
    click_id(&mut app, "retry-publish");
    assert!(state(&mut app) == Some(WikiState::Waiting));
    // One that waits can be taken back, and then it is a draft.
    click_id(&mut app, "publish-state");
    click_id(&mut app, "take-back");
    assert!(state(&mut app).is_none());
    assert!(reads(&mut app));
    assert!(is_on_screen(&mut app, "draft-note"));
    click_id(&mut app, "edit-draft");
    assert!(words(&mut app).contains("New Short"));
}

#[gpui_kit::test]
fn refused_in_the_trash(cx: &mut TestAppContext) {
    let mut app = open(cx);
    after_publish(&mut app, WikiState::Refused(Why::Trashed), None);
    click_id(&mut app, "restore-and-publish");
    assert!(state(&mut app) == Some(WikiState::Waiting));
}

/// It was answered in another window, or sync has gone on.
#[gpui_kit::test]
fn question_is_gone(cx: &mut TestAppContext) {
    let mut app = open(cx);
    after_publish(&mut app, WikiState::Asks, None);
    assert!(has_label(
        &mut app,
        "This changed by now. Look at it once more"
    ));
}

#[gpui_kit::test]
fn in_the_side_panel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    with(&mut app, |shell, window, cx| {
        shell.open_at_side(4, None, window, cx);
    });
    settle(&mut app);
    app.window(|window, cx| window.within("side-page").click("edit-page-button", cx));
    settle(&mut app);
    let page = with(&mut app, |shell, _, _| shell.side_page().unwrap());
    let is_open = |app: &mut TestApp| app.window(|_, cx| page.read(cx).editor.is_some());
    assert!(is_open(&mut app));
    type_text(&mut app, "Side ");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(!is_open(&mut app));
    assert!(app.window(|_, cx| page.read(cx).publish.is_some()));
    assert!(!is_editing(&mut app));
}

/// What happened at the side shows in the same page on the main screen too.
#[gpui_kit::test]
fn twice_on_the_screen(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 4);
    with(&mut app, |shell, window, cx| {
        shell.open_at_side(4, None, window, cx);
    });
    settle(&mut app);
    app.window(|window, cx| window.within("side-page").click("edit-page-button", cx));
    settle(&mut app);
    type_text(&mut app, "Side ");
    click_id(&mut app, "close-editor");
    assert_eq!(count(&mut app, "draft-note"), 2);
}

fn sets(app: &mut TestApp, state: WikiState) {
    wiki(app, |store| store.stand_in_answer(4, &state, None).unwrap());
    says(app, WikiEvent::Edits);
    settle(app);
}

/// The first one is on its way, so the second one waits behind it. Then the first is refused.
fn two_and_refused(app: &mut TestApp) {
    for words in ["One ", "Two "] {
        start(app, 4);
        type_text(app, words);
        press(app, "secondary-enter");
        settle(app);
        if words == "One " {
            sets(app, WikiState::Sending);
        }
    }
    assert_eq!(layers(app, 4).len(), 2);
    sets(app, WikiState::Refused(Why::Said("Too long".into())));
    assert!(matches!(state(app), Some(WikiState::Refused(_))));
    click_id(app, "publish-state");
}

/// Neither goes out: the second one has the text of the first.
#[gpui_kit::test]
fn back_to_draft_takes_both(cx: &mut TestAppContext) {
    let mut app = open(cx);
    two_and_refused(&mut app);
    click_id(&mut app, "take-back");
    assert!(state(&mut app).is_none());
    let (mut edits, mut kinds) = (Vec::new(), Vec::new());
    wiki(&mut app, |store| {
        edits = store.edits().unwrap();
        kinds = store.layers(4).unwrap().iter().map(|it| it.kind).collect();
    });
    assert!(edits.is_empty());
    assert!(kinds == [jirst_core::wiki::LayerKind::Draft]);
    let draft = adf::plain(&layers(&mut app, 4)[0].doc);
    assert!(draft.contains("One ") && draft.contains("Two "), "{draft}");
}

#[gpui_kit::test]
fn first_one_refused(cx: &mut TestAppContext) {
    let mut app = open(cx);
    two_and_refused(&mut app);
    click_id(&mut app, "retry-publish");
    // Then nothing waits for me any more.
    assert!(state(&mut app) == Some(WikiState::Waiting));
    let mut all = Vec::new();
    wiki(&mut app, |store| all = store.edits().unwrap());
    assert!(all.iter().all(|it| it.state == WikiState::Waiting) && all.len() == 2);
}

/// The editor is still open when something is wrong with what went out of it.
#[gpui_kit::test]
fn publish_fails_while_editing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "One ");
    let publish = |app: &mut TestApp| {
        let editor = editor(app);
        app.window(|window, cx| {
            let how = super::edit::How {
                stays: true,
                ..Default::default()
            };
            editor.update(cx, |it, cx| it.publish(how, window, cx));
        });
        settle(app);
    };
    publish(&mut app);
    assert!(!is_on_screen(&mut app, "publish-line"));
    let going = "Publishing. Confluence doesn't have it yet. Jirst sends it as soon as it can.";
    assert!(has_label(&mut app, going));
    sets(&mut app, WikiState::Refused(Why::Said("Too long".into())));
    let says = "What you published didn't arrive: Too long";
    assert!(has_label(&mut app, says));
    click_id(&mut app, "publish-needs");
    click_id(&mut app, "take-back");
    assert!(state(&mut app).is_none());
    assert!(!is_on_screen(&mut app, "publish-line"));
    // It is a draft again, and the keyboard is in the text.
    type_text(&mut app, "two ");
    stored(&mut app);
    let all = layers(&mut app, 4);
    assert_eq!(all.len(), 1);
    assert_eq!(adf::plain(&all[0].doc).trim(), "One two Short");

    let remark = jirst_core::wiki::edits::Remark::ChangedByConfluence;
    on_page(&mut app, |page, _| page.remarks = vec![remark]);
    assert!(is_on_screen(&mut app, "remarks"));
    click_id(&mut app, "read-remarks");
    assert!(!is_on_screen(&mut app, "remarks"));
    assert!(is_editing(&mut app));
}

#[gpui_kit::test]
fn typed_while_solving(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    press(&mut app, "secondary-a");
    type_text(&mut app, "My words");
    press(&mut app, "enter");
    type_text(&mut app, "And more");
    stored(&mut app);
    theirs(&mut app, vec![line("Words of Sam")], 2);
    stored(&mut app);
    click_id(&mut app, "solve");
    click_id(&mut app, ("keep-theirs", 0_usize));
    // The answers are still on their way.
    app.window(|window, cx| window.click("use-answers", cx));
    with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).focus(cx).focus(window, cx);
    });
    app.window(|window, cx| window.input(" typed", cx));
    settle(&mut app);
    stored(&mut app);
    stored(&mut app);
    let now = words(&mut app);
    assert!(
        now.contains("Words of Sam") && now.contains("And more typed") && !now.contains("My words"),
        "{now}"
    );
    assert!(!is_on_screen(&mut app, "conflict"));
    assert_eq!(adf::plain(&layers(&mut app, 4)[0].doc).trim(), now.trim());
}

/// The copy takes nothing for a while.
#[gpui_kit::test]
fn not_stored(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let shuts = |app: &mut TestApp, is_shut: bool| {
        with(app, |shell, _, _| match is_shut {
            true => shell.wiki.copy.close(),
            false => shell.wiki.copy.open_again(),
        });
    };
    let failed = "Not stored. Jirst can't write in its copy now. It tries again by itself.";
    with(&mut app, |shell, window, cx| {
        shell.open_at_side(4, None, window, cx);
    });
    start(&mut app, 4);
    shuts(&mut app, true);
    type_text(&mut app, "Mine ");
    stored(&mut app);
    assert!(has_label(&mut app, failed));
    // Publishing says that it didn't happen.
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(is_editing(&mut app));
    assert!(has_label(&mut app, super::edit::NOT_NOW));
    // The other view of the page doesn't take the only text there is.
    with(&mut app, |shell, window, cx| {
        let page = shell.side_page().unwrap();
        window.defer(cx, move |window, cx| {
            page.update(cx, |page, cx| page.start_edit(window, cx));
        });
    });
    assert!(is_editing(&mut app));
    assert!(words(&mut app).contains("Mine Short"));
    shuts(&mut app, false);
    app.wait(Duration::from_secs(6));
    settle(&mut app);
    assert!(!has_label(&mut app, failed));
    assert_eq!(layers(&mut app, 4).len(), 1);

    // It leaves the screen with letters that aren't stored, and tries again.
    shuts(&mut app, true);
    type_text(&mut app, "last ");
    on_page(&mut app, |page, _| page.editor = None);
    app.wait(Duration::from_secs(6));
    assert!(!is_editing(&mut app));
    shuts(&mut app, false);
    app.wait(Duration::from_secs(6));
    settle(&mut app);
    let now = adf::plain(&layers(&mut app, 4)[0].doc);
    assert_eq!(now.trim(), "Mine last Short");

    // A new editor starts with them, and not before they are stored.
    start(&mut app, 4);
    type_text(&mut app, "more ");
    shuts(&mut app, true);
    type_text(&mut app, "and ");
    on_page(&mut app, |page, _| page.editor = None);
    press(&mut app, "e");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    shuts(&mut app, false);
    start(&mut app, 4);
    let now = words(&mut app);
    assert!(now.contains("more ") && now.contains("and "), "{now}");

    // "Discard" throws them away too.
    shuts(&mut app, true);
    type_text(&mut app, "never ");
    on_page(&mut app, |page, _| page.editor = None);
    shuts(&mut app, false);
    let page = with(&mut app, |shell, _, _| shell.open_page().unwrap());
    app.window(|window, cx| page.update(cx, |it, cx| it.discard_draft(window, cx)));
    settle(&mut app);
    app.wait(Duration::from_secs(6));
    settle(&mut app);
    assert!(layers(&mut app, 4).is_empty());
}

#[gpui_kit::test]
fn title_comes_in(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "Mine ");
    let changes = |app: &mut TestApp, by: String, title: &str, words: &str, number: u64| {
        wiki(app, |store| {
            let new = Content {
                version: Some(version(number)),
                changed_by: Some(by),
                ..content(4, title)
            };
            store.put_content(&[new]).unwrap();
            let text = text(title, vec![line(words)], number);
            store.put_text(4, &text).unwrap();
        });
        says(app, WikiEvent::Changed(vec![4]));
        settle(app);
        stored(app);
    };
    changes(&mut app, "sam".into(), "New name", "Short", 2);
    let title = |app: &mut TestApp| in_editor(app, |it, cx| it.title.read(cx).line().to_string());
    assert_eq!(title(&mut app), "New name");
    assert!(words(&mut app).contains("Mine Short"));
    // The same place on another computer of mine.
    let me = on_page(&mut app, |page, _| page.me.clone());
    in_editor(&mut app, |it, _| it.news = None);
    changes(&mut app, me, "New name", "Other words entirely", 3);
    let says = "You changed the same place somewhere else. Your text stays until you solve it.";
    assert!(has_label(&mut app, says));
}

/// The title is far above what is in view.
#[gpui_kit::test]
fn no_title_far_below(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store.put_text(2, &text("Long page", long(200), 1)).unwrap();
    });
    start(&mut app, 2);
    let (title, body) = in_editor(&mut app, |it, _| (it.title.clone(), it.text.clone()));
    let focus = |app: &mut TestApp, it: &Entity<crate::editor::RichText>| {
        app.window(|window, cx| {
            gpui_kit::Focusable::focus_handle(it, cx).focus(window, cx);
        });
        settle(app);
    };
    focus(&mut app, &title);
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    focus(&mut app, &body);
    app.window(|_, cx| body.update(cx, |it, cx| it.put(150, gpui_kit::px(200.), cx)));
    settle(&mut app);
    assert!(app.window(|_, cx| !body.read(cx).is_at_top()));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "title-problem"));
    type_text(&mut app, "A name");
    // Scrolling away from it with the wheel leaves the keyboard there.
    app.window(|_, cx| body.update(cx, |it, cx| it.put(150, gpui_kit::px(200.), cx)));
    settle(&mut app);
    type_text(&mut app, " more");
    let line = app.window(|_, cx| title.read(cx).line().to_string());
    assert_eq!(line, "A name more");
}

/// A line never lies on the title for good, and what someone reads doesn't move for it.
#[gpui_kit::test]
fn lines_leave_the_title_free(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 4);
    with(&mut app, |shell, window, cx| {
        shell.open_at_side(2, None, window, cx);
    });
    let page = with(&mut app, |shell, _, _| shell.side_page().unwrap());
    app.window(|window, cx| window.within("side-page").click("edit-page-button", cx));
    settle(&mut app);
    let body = app.window(|_, cx| page.read(cx).editor.as_ref().unwrap().read(cx).text.clone());
    let top = |app: &mut TestApp| {
        app.peek(|_, _| {});
        app.window(|_, _| {});
        app.window(|_, cx| body.read(cx).top_of(0).unwrap())
    };
    let before = top(&mut app);
    publish(&mut app, long(95), 2);
    settle(&mut app);
    stored(&mut app);
    assert!(is_on_screen(&mut app, "news"));
    assert_eq!(top(&mut app), before);
    app.window(|_, cx| body.update(cx, |it, cx| it.go_to_top(cx)));
    settle(&mut app);
    app.window(|window, _| {
        let side = window.within("side-page");
        let (lines, title) = (
            side.find("lines").bounds(),
            side.find_by_label("Title").bounds(),
        );
        assert!(lines.bottom() <= title.top(), "{lines:?} {title:?}");
    });
    // And the room goes with the line.
    app.window(|window, cx| window.within("side-page").click("close-news", cx));
    settle(&mut app);
    app.window(|_, cx| body.update(cx, |it, cx| it.go_to_top(cx)));
    settle(&mut app);
    assert_eq!(top(&mut app), before);
}

/// "Discard" in the note, while the same page is open with an editor beside it.
#[gpui_kit::test]
fn discard_beside_the_editor(cx: &mut TestAppContext) {
    let mut app = open(cx);
    start(&mut app, 4);
    type_text(&mut app, "Wrong ");
    stored(&mut app);
    with(&mut app, |shell, window, cx| {
        shell.open_at_side(4, None, window, cx);
    });
    app.window(|window, cx| window.within("side-page").click("discard-draft", cx));
    settle(&mut app);
    click_id(&mut app, "ok");
    stored(&mut app);
    assert!(!is_editing(&mut app));
    assert!(layers(&mut app, 4).is_empty());
    assert!(!is_on_screen(&mut app, "draft-note"));
    // The keyboard stays in the view where I pressed it.
    let is_there = with(&mut app, |shell, window, cx| {
        let page = shell.side_page().unwrap();
        page.read(cx).has_keyboard(window, cx)
    });
    assert!(is_there);
    click_id(&mut app, "undo-discard");
    assert_eq!(
        adf::plain(&layers(&mut app, 4)[0].doc).trim(),
        "Wrong Short"
    );
}

/// A letter in a page of 30,000 characters with 20 tables, with drawing the frame.
#[gpui_kit::test]
#[cfg_attr(debug_assertions, ignore = "only means something in release")]
fn sixteen_ms(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let cell = |words: &str| json!({"type": "tableCell", "attrs": {}, "content": [line(words)]});
    let row = || {
        let cells = [
            cell("A few words"),
            cell("and some more"),
            cell("in a table"),
        ];
        json!({"type": "tableRow", "content": cells})
    };
    let table = || json!({"type": "table", "attrs": {}, "content": [row(), row(), row(), row()]});
    let mut blocks = Vec::new();
    for _ in 0..20 {
        blocks.extend((0..5).map(|_| line(&"word and word ".repeat(18))));
        blocks.push(table());
    }
    let letters: usize = blocks.iter().map(|it| adf::plain(it).len()).sum();
    assert!(letters > 25_000, "{letters}");
    wiki(&mut app, |store| {
        store.put_text(4, &text("Below it", blocks, 1)).unwrap();
    });
    go(&mut app, 4);
    scroll_to(&mut app, 60);
    press(&mut app, "e");
    settle(&mut app);
    let mut times: Vec<_> = (0..50)
        .map(|_| {
            // `input` draws frames of its own, and a person gets one for each letter.
            let key = gpui_kit::Keystroke::parse("a").unwrap();
            app.peek(|window, cx| {
                let from = Instant::now();
                window.dispatch_keystroke(key, cx);
                window.render_frame(cx);
                from.elapsed()
            })
        })
        .collect();
    let typed = words(&mut app).matches(&"a".repeat(50)).count();
    assert_eq!(typed, 1, "the letters arrived");
    times.sort();
    println!("a letter: {:?}, the slowest {:?}", times[25], times[49]);
    assert!(times[25] < Duration::from_millis(16), "{:?}", times[25]);
}
