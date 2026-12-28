//! Comments of a page and likes on the screen.

use std::{sync::Arc, time::Duration};

use gpui_kit::{Focusable, TestAppContext, point, px, test::TestWindowExt};
use jirst_core::wiki::{
    About, Comment, Content, Kind, Store, Text, WikiEvent,
    comments::{Stand, letters},
    edits::{Why, WikiState},
};
use serde_json::{Value, json};

use super::{
    comment_field::Place,
    halves::Halves,
    page_tests::{
        at, click_id, content, count, go, line, on_page, resize, says, scroll_to, settle, text,
        top, version, wiki, with,
    },
};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    testing::TestApp,
};

const ME: &str = "70121:sam";

/// The pages of [`page_tests`](super::page_tests), whose comments were read.
fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = super::page_tests::open(cx);
    wiki(&mut app, |store| {
        (1..=8).for_each(|id| store.comments_are_read(id).unwrap());
    });
    app
}

fn doc(words: &str) -> Value {
    json!({"type": "doc", "version": 1, "content": [line(words)]})
}

/// By Kim, below the page.
fn comment(id: u64, words: &str) -> Comment {
    Comment {
        id,
        page: 2,
        parent: None,
        by: Some("kim".into()),
        at: at(id as i64),
        version: version(1),
        doc: doc(words),
        likes: Some(0),
        liked: Some(false),
        about: None,
    }
}

fn on_words(id: u64, mark: &str, words: &str) -> Comment {
    let about = About {
        mark: mark.into(),
        words: words.into(),
        resolved: false,
        by: None,
        at: None,
    };
    Comment {
        about: Some(about),
        ..comment(id, &format!("About {words}"))
    }
}

fn mark(id: &str) -> Value {
    json!({"type": "annotation", "attrs": {"annotationType": "inlineComment", "id": id}})
}

fn put(app: &mut TestApp, blocks: Vec<Value>, comments: Vec<Comment>) {
    wiki(app, |store| {
        store.put_text(2, &text("Long page", blocks, 1)).unwrap();
        store.put_comments(&comments).unwrap();
    });
    says(app, WikiEvent::Changed(vec![2]));
    settle(app);
}

/// Lines 3 and 60 of the long page have a comment, and one is about the whole page.
fn talked(app: &mut TestApp) {
    let mut blocks = super::page_tests::long(80);
    blocks[3]["content"][0]["marks"] = json!([mark("m3")]);
    blocks[60]["content"][0]["marks"] = json!([mark("m60")]);
    let all = vec![
        on_words(103, "m3", "Line 3"),
        on_words(160, "m60", "Line 60"),
        comment(200, "About all of it"),
    ];
    put(app, blocks, all);
}

/// What the copy has, also of what isn't in Confluence yet.
fn said(app: &mut TestApp) -> Vec<(String, Stand)> {
    let mut all = Vec::new();
    wiki(app, |store: &mut Store| {
        let threads = store.threads(2, ME).unwrap();
        all = threads
            .iter()
            .flat_map(|it| {
                let lines = std::iter::once(&it.first).chain(&it.replies);
                lines.map(|line| {
                    let words = jirst_core::adf::plain(&line.comment.doc);
                    (words.trim().to_string(), it.stand.clone())
                })
            })
            .collect();
    });
    all
}

/// What a field says about why it didn't go.
fn problem(app: &mut TestApp) -> Option<String> {
    on_page(app, |page, cx| {
        let mut all = page.talks.fields.iter();
        all.find_map(|it| it.read(cx).problem.as_ref().map(|it| it.to_string()))
    })
}

fn last_said(app: &mut TestApp) -> String {
    with(app, |shell, _, _| shell.last_said())
}

/// Selects this whole line with the mouse.
fn select(app: &mut TestApp, words: &str) {
    let lines = on_page(app, |page, cx| page.reader.read(cx).lines_in_view());
    let at = lines.into_iter().find(|it| it.0 == words).unwrap().1;
    app.window(|window, cx| {
        let y = px(6.);
        window.drag(
            at.origin + point(px(0.), y),
            at.origin + point(px(300.), y),
            cx,
        );
    });
    settle(app);
}

fn opened(app: &mut TestApp) -> Option<u64> {
    on_page(app, |page, _| page.talks.open)
}

fn has_page_focus(app: &mut TestApp) -> bool {
    with(app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).reader.focus_handle(cx).is_focused(window)
    })
}

fn has_card_focus(app: &mut TestApp) -> bool {
    with(app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).talks.card.is_focused(window)
    })
}

#[gpui_kit::test]
fn write_reply_edit_and_delete(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 4);
    assert!(is_on_screen(&mut app, "comments"));
    click_label(&mut app, "Add a comment");
    type_text(&mut app, "First words");
    // Whoever says something for the first time watches the page.
    assert!(has_label(&mut app, "Watch this page"));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    let threads = |app: &mut TestApp| {
        on_page(app, |page, _| {
            let all = page.talks.all.iter();
            all.map(|it| {
                let words = |it: &jirst_core::wiki::comments::Shown| {
                    jirst_core::adf::plain(&it.comment.doc).trim().to_string()
                };
                let replies = it.replies.iter().map(words).collect::<Vec<_>>();
                (it.first.comment.id, words(&it.first), replies)
            })
            .collect::<Vec<_>>()
        })
    };
    let now = threads(&mut app);
    assert_eq!((now.len(), now[0].1.as_str()), (1, "First words"));
    let mut is_watched = None;
    wiki(&mut app, |store| {
        is_watched = store
            .watching(&jirst_core::wiki::Watched::Content(4))
            .unwrap();
    });
    assert_eq!(is_watched, Some(true));
    // The field is one line again.
    assert!(has_page_focus(&mut app));
    assert!(!is_on_screen(&mut app, "save-comment"));
    // The next one doesn't ask that again.
    click_label(&mut app, "Add a comment");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "save-comment"));
    assert!(!has_label(&mut app, "Watch this page"));

    let first = now[0].0;
    click_id(&mut app, format!("below-reply-{first}"));
    type_text(&mut app, "An answer");
    assert!(!has_label(&mut app, "Watch this page"));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(threads(&mut app)[0].2, ["An answer"]);
    assert!(!has_label(&mut app, "Reply"));

    click_id(&mut app, format!("below-edit-{first}"));
    press(&mut app, "secondary-end");
    type_text(&mut app, " and more");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(threads(&mut app)[0].1, "First words and more");

    // One with replies stays until those are gone.
    assert!(!is_on_screen(&mut app, format!("below-delete-{first}")));
    let reply = on_page(&mut app, |page, _| page.talks.all[0].replies[0].comment.id);
    click_id(&mut app, format!("below-delete-{reply}"));
    app.click("ok");
    settle(&mut app);
    assert_eq!(threads(&mut app)[0].2.len(), 0);
    assert!(has_page_focus(&mut app));
}

#[gpui_kit::test]
fn changed_elsewhere_while_editing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let mine = |words: &str, number| Comment {
        by: Some(ME.into()),
        version: version(number),
        ..comment(200, words)
    };
    put(&mut app, vec![line("Short")], vec![mine("Before", 1)]);
    click_id(&mut app, "below-edit-200");
    type_text(&mut app, "Mine ");
    put(
        &mut app,
        vec![line("Short")],
        vec![mine("From the browser", 2)],
    );
    press(&mut app, "secondary-enter");
    settle(&mut app);
    // Nothing went yet, and what they typed is there.
    assert_eq!(said(&mut app)[0].0, "From the browser");
    assert_eq!(
        problem(&mut app).as_deref(),
        Some("This comment changed since you started. Save again to go over that.")
    );
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(said(&mut app)[0].0.contains("Mine"));
}

/// Words with two comments: a press goes from one to the next.
#[gpui_kit::test]
fn overlapping(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    let mut both = line("one two");
    both["content"] = json!([
        {"type": "text", "text": "one ", "marks": [mark("a")]},
        {"type": "text", "text": "two", "marks": [mark("a"), mark("b")]},
    ]);
    let all = vec![on_words(101, "a", "one two"), on_words(102, "b", "two")];
    put(&mut app, vec![both, line("three")], all);
    click_label(&mut app, "Comment on: two");
    settle(&mut app);
    assert_eq!(opened(&mut app), Some(101));
    assert!(is_on_screen(&mut app, "comment-card"));
    click_label(&mut app, "Comment on: two");
    settle(&mut app);
    assert_eq!(opened(&mut app), Some(102));
    click_label(&mut app, "Comment on: two");
    settle(&mut app);
    assert_eq!(opened(&mut app), Some(101));

    // The keys do the same in the order of the text.
    press(&mut app, "secondary-alt-n");
    settle(&mut app);
    assert_eq!(opened(&mut app), Some(102));
    press(&mut app, "ctrl-,");
    settle(&mut app);
    assert_eq!(opened(&mut app), Some(101));
    assert!(has_card_focus(&mut app));
    press(&mut app, "escape");
    settle(&mut app);
    assert_eq!(opened(&mut app), None);
    assert!(has_page_focus(&mut app));
}

#[gpui_kit::test]
fn comment_on_selected_words(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    press(&mut app, "secondary-alt-c");
    settle(&mut app);
    assert_eq!(
        last_said(&mut app),
        "Select some text first. Confluence has no comments on code"
    );
    select(&mut app, "Line 3");
    assert!(is_on_screen(&mut app, "comment-on-words"));
    click_id(&mut app, "comment-on-words");
    assert!(is_on_screen(&mut app, "comment-card"));
    assert!(!is_on_screen(&mut app, "comment-on-words"));
    type_text(&mut app, "What is this?");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    let all = said(&mut app);
    assert_eq!(all.len(), 1);
    let text = json!({"type": "doc", "content": super::page_tests::long(80)});
    let before: String = letters(&text).into_iter().collect();
    let start = before.find("Line 3").unwrap();
    assert_eq!(
        all[0],
        ("What is this?".into(), Stand::Open(start..start + 6))
    );
    // Its words have a colour before Confluence knows them, and it is open.
    assert!(has_label(&mut app, "Comment on: Line 3"));
    assert!(opened(&mut app).is_some());
    assert!(!is_on_screen(&mut app, "comment-on-words"));
    assert!(is_on_screen(&mut app, "comment-card"));
}

/// What comes in between selecting and sending moves the words, and the comment goes along.
#[gpui_kit::test]
fn select_while_sync_comes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    select(&mut app, "Line 3");
    let more = [vec![line("New above")], super::page_tests::long(80)].concat();
    super::page_tests::publish(&mut app, more.clone(), 2);
    settle(&mut app);
    press(&mut app, "secondary-alt-c");
    settle(&mut app);
    type_text(&mut app, "Here");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    let text = json!({"type": "doc", "content": more});
    let words: String = letters(&text).into_iter().collect();
    let start = words.find("Line 3").unwrap();
    assert_eq!(
        said(&mut app),
        [("Here".into(), Stand::Open(start..start + 6))]
    );

    // When the words themselves go away, what they wrote stays.
    app.window(|window, cx| window.press("escape", cx));
    settle(&mut app);
    if is_on_screen(&mut app, "show-newer") {
        click_id(&mut app, "show-newer");
    }
    scroll_to(&mut app, 0);
    settle(&mut app);
    select(&mut app, "Line 5");
    press(&mut app, "secondary-alt-c");
    settle(&mut app);
    type_text(&mut app, "Still here");
    super::page_tests::publish(&mut app, vec![line("All new")], 3);
    settle(&mut app);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(
        problem(&mut app).as_deref(),
        Some("These words aren't on the page any more.")
    );
    app.window(|window, cx| {
        window.click("put-words-below", cx);
        window.click("put-words-below", cx);
    });
    settle(&mut app);
    let below = said(&mut app);
    assert_eq!(below.iter().filter(|it| it.1 == Stand::Footer).count(), 1);
    let all = said(&mut app);
    let last = all.iter().find(|it| it.1 == Stand::Footer).unwrap();
    assert!(last.0.contains("Line 5") && last.0.contains("Still here"));
}

/// Without room beside the text it comes in a panel over it.
#[gpui_kit::test]
fn narrow(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    talked(&mut app);
    click_label(&mut app, "Comment on: Line 3");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "comment-card"));
    resize(&mut app, 760., 640.);
    assert!(!is_on_screen(&mut app, "comment-card"));
    assert!(is_on_screen(&mut app, "comments-panel"));
    assert_eq!(opened(&mut app), Some(103));
    assert!(is_on_screen(&mut app, "panel-comment-103"));
    // One about the whole page is below it, and the panel makes room.
    click_id(&mut app, ("thread", 200_u64));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "comments-panel"));
    assert!(is_on_screen(&mut app, "below-comment-200"));
    assert!(has_page_focus(&mut app));
    scroll_to(&mut app, 0);
    select(&mut app, "Line 1");
    click_id(&mut app, "comment-on-words");
    click_id(&mut app, "close-comments");
    // An empty one doesn't keep someone from another.
    select(&mut app, "Line 2");
    click_id(&mut app, "comment-on-words");
    type_text(&mut app, "Two");
    let words = on_page(&mut app, |page, cx| {
        let field = page.talks.new_words(cx).unwrap().read(cx);
        matches!(&field.place, Place::Words(it) if it.words == "Line 2")
    });
    assert!(words);
    click_id(&mut app, "cancel-comment");
    app.click("ok");
    settle(&mut app);
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "comments-panel"));
    assert_eq!(opened(&mut app), None);
    // And straight away in a narrow window.
    click_label(&mut app, "Comment on: Line 3");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "comments-panel"));
    // One panel at a time.
    click_id(&mut app, "page-details");
    assert!(is_on_screen(&mut app, "details"));
    assert!(!is_on_screen(&mut app, "comments-panel"));
    click_id(&mut app, "page-comments");
    assert!(!is_on_screen(&mut app, "details"));
}

#[gpui_kit::test]
fn hundred_threads(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let mut blocks = super::page_tests::long(80);
    let mut all = Vec::new();
    for (at, block) in blocks.iter_mut().enumerate() {
        block["content"][0]["marks"] = json!([mark(&format!("m{at}"))]);
        all.push(on_words(
            1000 - at as u64,
            &format!("m{at}"),
            &format!("Line {at}"),
        ));
    }
    all.extend((0..40).map(|at| comment(2000 + at, &format!("Below {at}"))));
    put(&mut app, blocks, all);
    click_id(&mut app, "page-comments");
    // Only those in view are drawn, in the order of the text.
    let drawn = |app: &mut TestApp| {
        (0..80)
            .filter(|at| is_on_screen(app, ("thread", 1000 - at)))
            .collect::<Vec<u64>>()
    };
    let now = drawn(&mut app);
    assert!(now.len() < 30 && now.starts_with(&[0, 1, 2]), "{now:?}");
    // The other way round.
    click_id(&mut app, "order-comments");
    click_in_menu(&mut app, "Newest first");
    settle(&mut app);
    assert!(is_on_screen(&mut app, ("thread", 2039_u64)));
    assert!(drawn(&mut app).is_empty());
    // What comes in above the view doesn't move it.
    let at_top = |app: &mut TestApp| on_page(app, |page, _| page.first_in_panel());
    on_page(&mut app, |page, _| page.scroll_panel(20));
    let was = at_top(&mut app);
    wiki(&mut app, |store| {
        let reply = Comment {
            parent: Some(2003),
            ..comment(3000, "Late")
        };
        store.put_comments(&[reply]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    assert_eq!(at_top(&mut app), was);
    wiki(&mut app, |store| store.remove_comments(&[3000]).unwrap());
    app.restart();
    go(&mut app, 2);
    click_id(&mut app, "page-comments");
    // It stays that way.
    assert!(is_on_screen(&mut app, ("thread", 2039_u64)));

    // A thread that is far away comes in view, in the text and in the list.
    click_id(&mut app, "order-comments");
    click_in_menu(&mut app, "As on the page");
    settle(&mut app);
    press(&mut app, "ctrl-,");
    settle(&mut app);
    assert_eq!(opened(&mut app), Some(1000 - 79));
    assert!(is_on_screen(
        &mut app,
        format!("panel-comment-{}", 1000 - 79)
    ));

    // Below the page is a part of them, and more when someone asks.
    click_id(&mut app, "page-comments");
    on_page(&mut app, |page, cx| {
        page.reader.read(cx).list().scroll_to_end()
    });
    settle(&mut app);
    assert!(is_on_screen(&mut app, "older-comments"));
    let url = format!(
        "https://example.atlassian.net/wiki/spaces/HR/pages/2/Long?focusedCommentId={}",
        2000
    );
    super::page_tests::follow(&mut app, &url, super::links::How::Here);
    settle(&mut app);
    assert!(is_on_screen(&mut app, "below-comment-2000"));
    assert!(!is_on_screen(&mut app, "older-comments"));
}

#[gpui_kit::test]
fn unread_since_my_visit(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // Nobody was here before, so nothing is new.
    go(&mut app, 2);
    talked(&mut app);
    app.wait(Duration::from_secs(1));
    let new = |app: &mut TestApp| {
        on_page(app, |page, _| {
            let all = page.talks.all.iter().flat_map(super::comments::comments);
            let new = all.filter(|it| page.talks.is_unread(&it.comment, &page.me));
            new.map(|it| it.comment.id).collect::<Vec<_>>()
        })
    };
    assert_eq!(new(&mut app), [0_u64; 0]);
    go(&mut app, 4);
    let later = |id, by: &str| Comment {
        by: Some(by.into()),
        at: chrono::Utc::now() + chrono::TimeDelta::hours(1),
        ..comment(id, "Later")
    };
    wiki(&mut app, |store| {
        let all = [later(300, "kim"), later(301, ME)];
        store.put_comments(&all).unwrap();
    });
    go(&mut app, 2);
    app.wait(Duration::from_secs(1));
    // Not what this person wrote, and it stays new while they read.
    assert_eq!(new(&mut app), [300]);
    assert!(has_label(&mut app, "Comments, 5 open"));
    click_id(&mut app, "page-comments");
    click_id(&mut app, "filter-comments");
    click_in_menu(&mut app, "New since your last visit");
    settle(&mut app);
    assert!(is_on_screen(&mut app, ("thread", 300_u64)));
    assert!(!is_on_screen(&mut app, ("thread", 301_u64)));
    assert!(!is_on_screen(&mut app, ("thread", 103_u64)));
}

/// A text comes before its comments, and none yet isn't none.
#[gpui_kit::test]
fn not_here_yet(cx: &mut TestAppContext) {
    let mut app = super::page_tests::open(cx);
    go(&mut app, 4);
    assert!(is_on_screen(&mut app, "comments-not-here"));
    click_label(&mut app, "Add a comment");
    type_text(&mut app, "Hello");
    // Nobody knows whether they said something here before.
    assert!(!has_label(&mut app, "Watch this page"));
    click_id(&mut app, "page-comments");
    assert!(has_label(&mut app, super::comments::NOT_HERE));
    wiki(&mut app, |store| store.comments_are_read(4).unwrap());
    says(&mut app, WikiEvent::Changed(vec![4]));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "comments-not-here"));
    let watches = |app: &mut TestApp| {
        on_page(app, |page, cx| {
            let field = page.talks.field(&Place::New, cx).unwrap();
            field.read(cx).watches
        })
    };
    assert_eq!(watches(&mut app), Some(true));
    click_id(&mut app, "watch-with-comment");
    assert_eq!(watches(&mut app), Some(false));
    app.restart();
    go(&mut app, 4);
    assert_eq!(watches(&mut app), Some(false));
}

/// What every field of this page has, on the main screen or at the side.
fn halves(app: &mut TestApp, at_side: bool) -> Vec<String> {
    with(app, |shell, _, cx| {
        let page = match at_side {
            true => shell.side_page(),
            false => shell.open_page(),
        };
        let page = page.unwrap();
        let fields = page.read(cx).talks.fields.iter();
        let words = fields.filter_map(|it| it.read(cx).body(cx));
        words
            .map(|it| jirst_core::adf::plain(&it).trim().to_string())
            .collect()
    })
}

/// One text per place, wherever the page is open.
#[gpui_kit::test]
fn open_twice(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1700., 800.);
    let link = "https://example.atlassian.net/wiki/spaces/HR/pages/4/Below";
    go(&mut app, 4);
    super::page_tests::follow(&mut app, link, super::links::How::Side);
    let write = |app: &mut TestApp, words: &str| {
        with(app, |shell, _, cx| {
            let page = shell.side_page().unwrap();
            page.update(cx, |page, cx| page.write_at(Place::New, cx));
        });
        type_text(app, words);
        app.wait(Duration::from_secs(2));
        settle(app);
    };
    write(&mut app, "At the side");
    assert_eq!(halves(&mut app, false), ["At the side"]);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(halves(&mut app, true).is_empty() && halves(&mut app, false).is_empty());

    // Another page is on the main screen, and this one has a view there from before.
    write(&mut app, "Unfinished");
    go(&mut app, 2);
    click_id(&mut app, "side-to-main");
    settle(&mut app);
    assert_eq!(halves(&mut app, false), ["Unfinished"]);
    let mut count = 0;
    wiki(&mut app, |store| {
        count = store.threads(4, ME).unwrap().len()
    });
    assert_eq!(count, 1);
}

#[gpui_kit::test]
fn typed_while_it_goes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    put(&mut app, vec![line("Short")], vec![comment(200, "Hello")]);
    click_id(&mut app, "below-reply-200");
    type_text(&mut app, "First");
    app.window(|window, cx| {
        window.press("secondary-enter", cx);
        window.press("secondary-enter", cx);
    });
    // The copy didn't take it yet.
    app.window(|window, cx| window.input(" and more", cx));
    settle(&mut app);
    // It went once, and what came after it is there.
    let replies = said(&mut app).iter().filter(|it| it.0 == "First").count();
    assert_eq!((replies, said(&mut app).len()), (1, 2));
    assert_eq!(halves(&mut app, false), ["First and more"]);
    assert!(
        problem(&mut app)
            .unwrap()
            .contains("Save makes another comment")
    );
    app.restart();
    go(&mut app, 2);
    assert_eq!(halves(&mut app, false), ["First and more"]);
}

fn set_state(app: &mut TestApp, edit: i64, state: WikiState) {
    wiki(app, |store| store.stand_in_state(edit, &state).unwrap());
    says(app, WikiEvent::Edits);
}

#[gpui_kit::test]
fn refused(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    put(&mut app, vec![line("Short")], vec![]);
    click_label(&mut app, "Add a comment");
    type_text(&mut app, "Mine");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    let edit = on_page(&mut app, |page, _| page.talks.all[0].first.edits[0].id);
    set_state(
        &mut app,
        edit,
        WikiState::Refused(Why::Said("Too long".into())),
    );
    settle(&mut app);
    assert!(is_on_screen(&mut app, format!("below-stopped-{edit}")));
    click_id(&mut app, format!("below-copy-text-{edit}"));
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert_eq!(copied.trim(), "Mine");
    click_id(&mut app, format!("below-try-again-{edit}"));
    assert!(!is_on_screen(&mut app, format!("below-stopped-{edit}")));
    set_state(
        &mut app,
        edit,
        WikiState::Refused(Why::Said("Too long".into())),
    );
    settle(&mut app);
    click_id(&mut app, format!("below-discard-{edit}"));
    app.click("ok");
    settle(&mut app);
    assert_eq!(said(&mut app).len(), 0);
}

fn with_halves<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut Halves, &mut gpui_kit::Context<Halves>) -> R,
) -> R {
    let shell = app.shell();
    let halves = app.cx.read(|cx| shell.read(cx).wiki.halves.clone());
    app.cx.update(|cx| halves.update(cx, act))
}

/// A page and a comment can get their real ids at any moment. There is still one text.
#[gpui_kit::test]
fn real_ids_of_half_written(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let (was, real) = (jirst_core::edits::new_id(), 500);
    let (old, new) = (
        (was, format!("answer {was}")),
        (real, format!("answer {real}")),
    );
    let half = |words: &str| Some(json!({"doc": doc(words)}));
    let ids = std::collections::HashMap::from([(was, real)]);
    with_halves(&mut app, |halves, cx| {
        halves.set(&old, half("Newest"), cx);
        assert_eq!(halves.temporary(), [was, was]);
        // The copy has renamed it already, with an older text.
        halves.learn(&ids);
        halves.read(real, vec![(new.1.clone(), half("Older").unwrap())]);
        assert_eq!(halves.places(was), std::slice::from_ref(&new.1));
        assert_eq!(halves.text(&new), half("Newest").as_ref());
        // It comes while the answer is on its way.
        let number = halves.number(&old);
        halves.start(&old, cx);
        halves.learn(&ids);
        assert!(halves.finish(&old, Some(number), cx));
        assert!(!halves.is_busy(&new) && halves.text(&new).is_none());
        halves.read(real, vec![(new.1.clone(), half("Older").unwrap())]);
        assert!(halves.places(real).is_empty());
    });
}

/// Jirst closes while a comment is on its way.
#[gpui_kit::test]
fn closes_while_it_goes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let key = (4, "new".to_string());
    let half = |words: &str| Some(json!({"doc": doc(words)}));
    let stored = |app: &mut TestApp| {
        let mut found = None;
        wiki(app, |store| found = store.half_comment(4, "new").unwrap());
        found
    };
    // It never went.
    with_halves(&mut app, |halves, cx| {
        halves.set(&key, half("First"), cx);
        halves.start(&key, cx);
        halves.store_now();
    });
    assert_eq!(stored(&mut app), half("First"));
    // It went, and that isn't undone.
    let (written, number) = with_halves(&mut app, |halves, cx| {
        halves.finish(&key, None, cx);
        let number = halves.set(&key, half("Second"), cx);
        (halves.start(&key, cx), number)
    });
    wiki(&mut app, |store| {
        store.set_half_comment(4, "new", None).unwrap();
        *written.lock().unwrap() = number;
    });
    with_halves(&mut app, |halves, _| halves.store_now());
    assert_eq!(stored(&mut app), None);
    // Someone typed on.
    with_halves(&mut app, |halves, cx| {
        halves.set(&key, half("Second and more"), cx);
        halves.store_now();
    });
    assert_eq!(stored(&mut app), half("Second and more"));
}

/// Of every kind of field, each on its own.
#[gpui_kit::test]
fn half_written(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    let mine = Comment {
        by: Some(ME.into()),
        ..comment(201, "Mine")
    };
    put(
        &mut app,
        vec![line("Short")],
        vec![comment(200, "Hello"), mine],
    );
    select(&mut app, "Short");
    press(&mut app, "secondary-alt-c");
    settle(&mut app);
    type_text(&mut app, "On words");
    click_label(&mut app, "Add a comment");
    type_text(&mut app, "For all");
    click_id(&mut app, "below-reply-200");
    type_text(&mut app, "To Kim");
    app.wait(Duration::from_secs(2));
    // Quitting right after typing keeps it too.
    click_id(&mut app, "below-edit-201");
    press(&mut app, "secondary-end");
    type_text(&mut app, " and more");
    app.restart();
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    let half = |app: &mut TestApp| {
        let mut all = on_page(app, |page, cx| {
            let all = page.talks.fields.iter();
            all.filter_map(|it| {
                let it = it.read(cx);
                let words = jirst_core::adf::plain(&it.body(cx)?);
                let place = match &it.place {
                    Place::New => "new".to_string(),
                    Place::Words(words) => words.words.clone(),
                    Place::Answer(id) => format!("answer {id}"),
                    Place::Edit(id, _) => format!("edit {id}"),
                };
                Some((place, words.trim().to_string()))
            })
            .collect::<Vec<_>>()
        });
        all.sort();
        all
    };
    let all = [
        ("Short", "On words"),
        ("answer 200", "To Kim"),
        ("edit 201", "Mine and more"),
        ("new", "For all"),
    ];
    let all = all.map(|(place, words)| (place.to_string(), words.to_string()));
    assert_eq!(half(&mut app), all);
    assert!(is_on_screen(&mut app, "comment-card"));

    // Sending one takes it away and leaves the others.
    click_label(&mut app, "Add a comment");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(half(&mut app), all[..3]);
    app.restart();
    go(&mut app, 2);
    assert_eq!(half(&mut app), all[..3]);
    // Throwing one away asks first.
    click_label(&mut app, "Change the comment");
    press(&mut app, "escape");
    app.click("ok");
    settle(&mut app);
    assert_eq!(half(&mut app), all[..2]);

    // The one that it answers is gone. The text isn't.
    wiki(&mut app, |store| store.remove_comments(&[200]).unwrap());
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    assert_eq!(half(&mut app), all[..2]);
    assert!(has_label(
        &mut app,
        "This comment is gone. Copy your text to keep it."
    ));
}

#[gpui_kit::test]
fn no_right_to_comment(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    talked(&mut app);
    wiki(&mut app, |store| {
        let page = Content {
            operations: Some(vec!["read".into()]),
            ..content(2, "Long page")
        };
        store.put_content(&[page]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    // The comments and likes stay, and what needs the right goes.
    select(&mut app, "Line 5");
    assert!(!is_on_screen(&mut app, "comment-on-words"));
    press(&mut app, "secondary-alt-c");
    settle(&mut app);
    assert_eq!(
        last_said(&mut app),
        "Confluence doesn't allow you to comment here"
    );
    click_label(&mut app, "Comment on: Line 3");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "card-comment-103"));
    assert!(is_on_screen(&mut app, "card-like-103"));
    assert!(!is_on_screen(&mut app, "card-reply-103"));
    assert!(!is_on_screen(&mut app, "card-resolve-103"));
    on_page(&mut app, |page, cx| {
        page.reader.read(cx).list().scroll_to_end()
    });
    settle(&mut app);
    assert!(is_on_screen(&mut app, "no-comments"));
    assert!(!has_label(&mut app, "Add a comment"));
}

#[gpui_kit::test]
fn focus_after_resolve(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    talked(&mut app);
    click_label(&mut app, "Comment on: Line 3");
    settle(&mut app);
    click_id(&mut app, "card-resolve-103");
    // It leaves the text, and the keyboard goes back there.
    assert!(!is_on_screen(&mut app, "comment-card"));
    assert!(!has_label(&mut app, "Comment on: Line 3"));
    assert!(has_page_focus(&mut app));
    app.wait(Duration::from_secs(1));
    click_id(&mut app, "undo-resolve");
    app.wait(Duration::from_secs(1));
    assert!(has_label(&mut app, "Comment on: Line 3"));

    // In the panel it stays, and so does the keyboard.
    click_id(&mut app, "page-comments");
    app.wait(Duration::from_secs(11));
    click_id(&mut app, ("thread", 103_u64));
    click_id(&mut app, "panel-resolve-103");
    app.wait(Duration::from_secs(11));
    assert!(!has_label(&mut app, "Comment on: Line 3"));
    assert!(is_on_screen(&mut app, ("thread", 103_u64)));
    let in_panel = with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        let panel = page.read(cx).talks.panel.as_ref().unwrap().focus.clone();
        panel.contains_focused(window, cx)
    });
    assert!(in_panel);
    // From there it can come back.
    click_id(&mut app, "panel-resolve-103");
    assert!(has_label(&mut app, "Comment on: Line 3"));

    // Deleting the open one does the same as resolving it.
    wiki(&mut app, |store| {
        let mine = Comment {
            by: Some(ME.into()),
            ..on_words(103, "m3", "Line 3")
        };
        store.put_comments(&[mine]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    click_id(&mut app, "page-comments");
    click_label(&mut app, "Comment on: Line 3");
    settle(&mut app);
    click_id(&mut app, "card-delete-103");
    app.click("ok");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "comment-card"));
    assert!(has_page_focus(&mut app));
}

#[gpui_kit::test]
fn colours_off(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    talked(&mut app);
    assert!(has_label(&mut app, "Comment on: Line 3"));
    click_id(&mut app, "page-comments");
    click_id(&mut app, "comment-colours");
    assert!(!has_label(&mut app, "Comment on: Line 3"));
    // The open one shows, or nobody would know what it is about.
    click_id(&mut app, ("thread", 103_u64));
    assert!(has_label(&mut app, "Comment on: Line 3"));
    app.restart();
    go(&mut app, 2);
    assert!(!has_label(&mut app, "Comment on: Line 3"));
}

#[gpui_kit::test]
fn likes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    put(
        &mut app,
        vec![line("Short")],
        vec![Comment {
            likes: Some(2),
            ..comment(200, "Hello")
        }],
    );
    on_page(&mut app, |page, _| {
        let names = [("kim", "Kim"), ("robin", "Robin")];
        let names = names
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .to_vec();
        page.talks.ask_likers = Some(Arc::new(move |_| Ok(names.clone())));
    });
    let likes = |app: &mut TestApp| {
        on_page(app, |page, _| {
            let it = &page.talks.all[0].first.comment;
            (it.likes, it.liked)
        })
    };
    click_id(&mut app, "below-like-200");
    assert_eq!(likes(&mut app), (Some(3), Some(true)));
    click_id(&mut app, "below-likes-200");
    // Confluence can be behind on what this person just did.
    for name in ["Kim", "Robin"] {
        assert!(has_label(&mut app, name), "{name}");
    }
    assert_eq!(count(&mut app, "likers"), 1);
    assert!(is_on_screen(&mut app, ("liker", 2_usize)));
    press(&mut app, "escape");
    settle(&mut app);
    click_id(&mut app, "below-like-200");
    assert_eq!(likes(&mut app), (Some(2), Some(false)));

    // A page has the same.
    wiki(&mut app, |store| {
        let page = Content {
            extras: Some(jirst_core::wiki::Extras {
                liked: Some(false),
                ..Default::default()
            }),
            ..content(2, "Long page")
        };
        store.put_content(&[page]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    click_id(&mut app, "page-like-2");
    let liked = on_page(&mut app, |page, _| {
        let extras = page.about.as_ref().unwrap().content.extras.clone().unwrap();
        (extras.likes, extras.liked)
    });
    assert_eq!(liked, (1, Some(true)));
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    wiki(&mut app, |store| {
        let blog = Content {
            kind: Kind::Blog,
            parent: None,
            ..content(8, "News")
        };
        store.put_content(&[blog]).unwrap();
        let words: Text = text("News", vec![line("Short")], 1);
        store.put_text(8, &words).unwrap();
        let all = [
            Comment {
                page: 8,
                ..comment(400, "By who wrote it")
            },
            Comment {
                page: 8,
                by: Some("sam".into()),
                ..comment(401, "By someone else")
            },
        ];
        store.put_comments(&all).unwrap();
    });
    go(&mut app, 8);
    for label in [
        "Comments below the page, 2",
        "2 comments",
        "Comment by Kim",
        "Comment by Sam",
        "Reply to the comment by Kim",
        "Like the comment by Sam",
        "Copy link to the comment by Sam",
        "Author",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
    assert_eq!(count(&mut app, "is-author"), 1);

    go(&mut app, 2);
    talked(&mut app);
    click_id(&mut app, "page-comments");
    for label in [
        "Comments of this page, 3 conversations",
        "Comment by Kim on: Line 3. About Line 3",
        "Comment by Kim. About all of it",
        "Which comments show: All comments",
        "The order of the comments: As on the page",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
    click_id(&mut app, "page-comments");
    click_label(&mut app, "Comment on: Line 3");
    settle(&mut app);
    assert!(has_label(&mut app, "Comments on: Line 3"));
    let _ = top(&mut app);
}

/// Without a mouse, from the page to the comment and back.
#[gpui_kit::test]
fn comment_with_only_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    press(&mut app, "f7");
    settle(&mut app);
    assert!(has_page_focus(&mut app));
    assert!(last_said(&mut app).starts_with("Shift and the arrows"));
    press(&mut app, "down");
    press(&mut app, "home");
    press(&mut app, "shift-end");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "comment-on-words"));
    let chosen = on_page(&mut app, |page, cx| page.reader.read(cx).selection(cx));
    let chosen = chosen.unwrap().plain;
    press(&mut app, "secondary-alt-c");
    settle(&mut app);
    type_text(&mut app, "From the keyboard");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(said(&mut app).len(), 1);
    assert!(has_label(&mut app, &format!("Comment on: {chosen}")));
}

/// A page that went away says that, for each kind of key.
#[gpui_kit::test]
fn keys_on_a_page_that_is_gone(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    says(&mut app, WikiEvent::Gone(vec![2]));
    settle(&mut app);
    for key in ["f7", "ctrl-alt-f", "ctrl-alt-a", "secondary-alt-s", "t"] {
        with(&mut app, |shell, _, cx| shell.say("Before".into(), cx));
        press(&mut app, key);
        let said = last_said(&mut app);
        assert_eq!(said, "This is gone, or you can't see it", "{key}");
    }
}

/// The keys that Confluence has for the comments.
#[gpui_kit::test]
fn keys_of_confluence(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 800.);
    go(&mut app, 2);
    press(&mut app, "secondary-shift-u");
    settle(&mut app);
    assert_eq!(
        last_said(&mut app),
        "This is the first time that you are here"
    );
    talked(&mut app);
    press(&mut app, "ctrl-.");
    settle(&mut app);
    let first = opened(&mut app);
    assert!(first.is_some());
    press(&mut app, "ctrl-]");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "comments-panel"));
    press(&mut app, "ctrl-]");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "comments-panel"));
}
