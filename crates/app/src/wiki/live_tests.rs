//! Live docs on the screen. When something goes to Confluence, and what others do meanwhile, is
//! tested in the core.

use chrono::Utc;
use gpui_kit::{TestAppContext, test::TestWindowExt};
use jirst_core::{
    adf,
    sync::SyncEvent,
    wiki::{
        Content, Text, WikiEvent,
        edits::{Why, WikiEdit, WikiState},
    },
};
use serde_json::Value;

use super::{
    edit_tests::{editor, in_editor, is_editing, layers, stored, words},
    links::How,
    page_tests::{
        SITE, click_id, content, follow, go, line, long, on_page, open as open_site, says, settle,
        side, text, version, wiki,
    },
};
use crate::{
    Screen,
    board::tests::{click_label, has_label, is_on_screen, press, type_text},
    testing::TestApp,
};

const LIVE: u64 = 5;

/// The site of the pages, with a live doc that has a long text.
fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = open_site(cx);
    put(&mut app, long(80), 1);
    app
}

/// It opens for editing in the frame after the first one.
fn go_live(app: &mut TestApp) {
    go(app, LIVE);
    app.peek(|_, _| {});
    settle(app);
}

fn put(app: &mut TestApp, blocks: Vec<Value>, number: u64) {
    wiki(app, |store| {
        let doc = Content {
            live: true,
            version: Some(version(number)),
            operations: Some(vec!["read".into(), "update".into()]),
            changed_by: Some("sam".into()),
            ..content(LIVE, "Notes")
        };
        store.put_content(&[doc]).unwrap();
        store
            .put_text(LIVE, &text("Notes", blocks, number))
            .unwrap();
    });
}

fn theirs(app: &mut TestApp, blocks: Vec<Value>, number: u64) {
    put(app, blocks, number);
    says(app, WikiEvent::Changed(vec![LIVE]));
    settle(app);
}

fn edits(app: &mut TestApp) -> Vec<WikiEdit> {
    wiki(app, |store| store.edits().unwrap())
}

fn is_held(app: &mut TestApp) -> bool {
    edits(app)[0].is_held(Utc::now())
}

fn is_resting(app: &mut TestApp) -> bool {
    in_editor(app, |it, _| it.is_resting)
}

/// What the only edit has.
fn waits(app: &mut TestApp) -> String {
    let all: Vec<Text> = layers(app, LIVE);
    assert_eq!(all.len(), 1);
    adf::plain(&all[0].doc)
}

fn says_state(app: &mut TestApp, word: &str) -> bool {
    app.window(|window, _| {
        let state = window.find("draft-state");
        state.label().is_some_and(|it| it.starts_with(word))
    })
}

#[gpui_kit::test]
fn opens_for_editing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, LIVE);
    let page = on_page(&mut app, |page, cx| page.focus(cx));
    app.window(|window, cx| page.focus(window, cx));
    app.peek(|_, _| {});
    settle(&mut app);
    assert!(is_editing(&mut app) && is_resting(&mut app));
    assert!(says_state(&mut app, "Saved"));
    assert!(is_on_screen(&mut app, "rest-hint"));
    for gone in ["publish", "preview", "more-publishing", "close-editor"] {
        assert!(!is_on_screen(&mut app, gone), "{gone}");
    }
    // Keys that nobody meant for the text don't get in it. Those that scroll do that.
    let before = words(&mut app);
    let top = in_editor(&mut app, |it, cx| it.text.read(cx).place().unwrap().0);
    press(&mut app, "x");
    press(&mut app, "pagedown");
    settle(&mut app);
    assert_eq!(words(&mut app), before);
    let now = in_editor(&mut app, |it, cx| it.text.read(cx).place().unwrap().0);
    assert!(now > top, "{top} {now}");
    stored(&mut app);
    assert!(edits(&mut app).is_empty());
    // "E" goes into the text.
    press(&mut app, "e");
    settle(&mut app);
    assert!(!is_resting(&mut app));
    assert!(!is_on_screen(&mut app, "rest-hint"));
    type_text(&mut app, "x");
    assert_ne!(words(&mut app), before);
}

/// What someone types waits for a pause, and leaving is one.
#[gpui_kit::test]
fn typed_and_left(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "One ");
    stored(&mut app);
    assert!(is_held(&mut app));
    assert!(says_state(&mut app, "Saving"));
    // It isn't in the list, because it goes by itself in a moment.
    assert!(!is_on_screen(&mut app, "pending"));
    app.sync_says(SyncEvent::Offline);
    assert!(says_state(&mut app, "Waiting"));
    type_text(&mut app, "two ");
    go(&mut app, 3);
    assert!(!is_held(&mut app));
    assert!(waits(&mut app).contains("One two"));
    app.restart();
    // Someone who only looks sends nothing.
    wiki(&mut app, |store| {
        let id = store.edits().unwrap()[0].id;
        store.back_to_draft(id).unwrap().unwrap();
        store.discard(LIVE).unwrap();
    });
    go_live(&mut app);
    assert!(is_editing(&mut app));
    go(&mut app, 3);
    app.restart();
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn saved_with_a_key(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "One ");
    stored(&mut app);
    assert!(is_held(&mut app));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(is_editing(&mut app));
    assert!(!is_held(&mut app));
}

/// The window just goes: it is sent now, or by the next start.
#[gpui_kit::test]
fn leave_and_close(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "Last words ");
    app.restart();
    assert!(!is_held(&mut app));
    assert!(waits(&mut app).contains("Last words"));
    // Also when the copy had the letters already, but not that they can go.
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "Really ");
    stored(&mut app);
    assert!(is_held(&mut app));
    app.restart();
    assert!(!is_held(&mut app));
}

#[gpui_kit::test]
fn only_read(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go_live(&mut app);
    click_id(&mut app, "only-read");
    assert!(!is_editing(&mut app));
    // It stays that way until Jirst closes.
    go(&mut app, 3);
    go_live(&mut app);
    assert!(!is_editing(&mut app));
    press(&mut app, "secondary-shift-e");
    settle(&mut app);
    assert!(is_editing(&mut app) && !is_resting(&mut app));
    // Also from inside the text, with what was typed.
    type_text(&mut app, "New ");
    press(&mut app, "secondary-shift-e");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    assert!(!is_held(&mut app));
    press(&mut app, "e");
    settle(&mut app);
    go(&mut app, 3);
    go_live(&mut app);
    assert!(is_editing(&mut app));
    // A page has nothing of this.
    go(&mut app, 3);
    press(&mut app, "secondary-shift-e");
    settle(&mut app);
    assert!(!is_editing(&mut app));
}

#[gpui_kit::test]
fn stays_a_page_to_read(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // At the side.
    go(&mut app, 3);
    let url = format!("{SITE}/wiki/pages/viewpage.action?pageId={LIVE}");
    follow(&mut app, &url, How::Side);
    assert_eq!(side(&mut app), Some(LIVE));
    let is_edited = super::page_tests::with(&mut app, |shell, _, cx| {
        shell.side_page().unwrap().read(cx).editor.is_some()
    });
    assert!(!is_edited);
    // For someone who may not change it.
    wiki(&mut app, |store| {
        let doc = Content {
            live: true,
            operations: Some(vec!["read".into()]),
            ..content(LIVE, "Notes")
        };
        store.put_content(&[doc]).unwrap();
    });
    go_live(&mut app);
    assert!(!is_editing(&mut app));
    // With a draft from when it was a page. Only this person decides that it goes.
    put(&mut app, long(3), 1);
    go(&mut app, 3);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "Old ");
    go(&mut app, 3);
    app.restart();
    wiki(&mut app, |store| {
        let id = store.edits().unwrap()[0].id;
        store.back_to_draft(id).unwrap().unwrap();
    });
    go_live(&mut app);
    assert!(!is_editing(&mut app));
    assert!(is_on_screen(&mut app, "draft-note"));
    assert!(edits(&mut app).is_empty());
    click_id(&mut app, "edit-draft");
    stored(&mut app);
    assert!(waits(&mut app).contains("Old"));
    assert!(says_state(&mut app, "Saving"));
}

/// Undo stops where words of others came in.
#[gpui_kit::test]
fn no_undo_across_a_merge(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(&mut app, vec![line("One"), line("Two")], 1);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "Mine ");
    stored(&mut app);
    theirs(&mut app, vec![line("One"), line("Two of Sam")], 2);
    stored(&mut app);
    let both = words(&mut app);
    assert!(
        both.contains("Mine One") && both.contains("Two of Sam"),
        "{both}"
    );
    press(&mut app, "secondary-z");
    press(&mut app, "secondary-z");
    assert_eq!(words(&mut app), both);
    assert!(is_on_screen(&mut app, "news"));
    // Others type all the time, so once is enough.
    click_id(&mut app, "close-news");
    theirs(&mut app, vec![line("One"), line("Two of Sam!")], 3);
    stored(&mut app);
    assert!(words(&mut app).contains("Two of Sam!"));
    assert!(!is_on_screen(&mut app, "news"));
}

#[gpui_kit::test]
fn the_same_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(&mut app, vec![line("One")], 1);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    press(&mut app, "secondary-a");
    type_text(&mut app, "Mine");
    stored(&mut app);
    theirs(&mut app, vec![line("Of Sam")], 2);
    stored(&mut app);
    assert!(is_on_screen(&mut app, "conflict"));
    assert!(says_state(&mut app, "Waiting"));
    click_id(&mut app, "solve");
    settle(&mut app);
    click_id(&mut app, ("keep-both", 0_usize));
    click_id(&mut app, "use-answers");
    stored(&mut app);
    assert!(!is_on_screen(&mut app, "conflict"));
    let both = words(&mut app);
    assert!(both.contains("Mine") && both.contains("Of Sam"), "{both}");
    // The answer goes out like something that someone typed.
    assert!(edits(&mut app)[0].state == WikiState::Waiting);
    let goes = waits(&mut app);
    assert!(goes.contains("Mine") && goes.contains("Of Sam"), "{goes}");
}

#[gpui_kit::test]
fn refused_says_why(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "One ");
    stored(&mut app);
    let refused = WikiState::Refused(Why::NotAllowed);
    wiki(&mut app, |store| {
        store.stand_in_answer(LIVE, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    settle(&mut app);
    assert!(is_editing(&mut app));
    let line = "What you typed didn't arrive: Confluence doesn't allow you to change this";
    assert!(has_label(&mut app, line));
    // Typing on loses nothing and asks nothing again.
    type_text(&mut app, "two ");
    stored(&mut app);
    assert!(edits(&mut app)[0].state == refused);
    assert!(waits(&mut app).contains("One two"));
}

#[gpui_kit::test]
fn without_a_title(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    let title = in_editor(&mut app, |it, _| it.title.clone());
    app.window(|window, cx| {
        let focus = gpui_kit::Focusable::focus_handle(title.read(cx), cx);
        focus.focus(window, cx);
    });
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    stored(&mut app);
    assert!(says_state(&mut app, "Not saved"));
    assert!(edits(&mut app).is_empty());
    type_text(&mut app, "New title");
    stored(&mut app);
    assert!(says_state(&mut app, "Saving"));
    assert_eq!(edits(&mut app).len(), 1);
}

/// The login expires while someone types. They sign in again and type on.
#[gpui_kit::test]
fn signed_out_while_typing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    for id in [LIVE, 3] {
        go(&mut app, id);
        press(&mut app, "e");
        settle(&mut app);
        type_text(&mut app, "Typed ");
        app.sync_says(SyncEvent::SignInNeeded);
        type_text(&mut app, "after ");
        assert!(is_editing(&mut app));
        click_label(&mut app, "Sign in again to keep syncing");
        app.window(|window, cx| {
            window.input("another token", cx);
            window.press("enter", cx);
        });
        app.settle();
        settle(&mut app);
        assert!(app.screen() == Screen::Main);
        assert!(is_editing(&mut app), "{id}");
        assert!(words(&mut app).contains("Typed after"));
        let _ = editor(&mut app);
    }
}

/// Solved from the list after a restart, while nobody is in the text yet.
#[gpui_kit::test]
fn solved_from_the_list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(&mut app, vec![line("One")], 1);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    press(&mut app, "secondary-a");
    type_text(&mut app, "Mine");
    stored(&mut app);
    theirs(&mut app, vec![line("Of Sam")], 2);
    stored(&mut app);
    go(&mut app, 3);
    app.restart();
    let id = edits(&mut app)[0].id as u64;
    // Sync marks it when the text of Sam comes in.
    wiki(&mut app, |store| {
        store
            .stand_in_state(id as i64, &WikiState::Conflict)
            .unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    settle(&mut app);
    click_id(&mut app, "pending");
    click_id(&mut app, ("see-wiki-edit", id));
    app.peek(|_, _| {});
    settle(&mut app);
    click_id(&mut app, ("keep-both", 0_usize));
    click_id(&mut app, "use-answers");
    settle(&mut app);
    assert!(edits(&mut app)[0].state == WikiState::Waiting);
    assert!(!is_held(&mut app));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(!is_held(&mut app));
    let goes = waits(&mut app);
    assert!(goes.contains("Mine") && goes.contains("Of Sam"), "{goes}");
}

/// "Don't send", with the live doc open. Nothing sends it again but the person.
#[gpui_kit::test]
fn taken_back(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(&mut app, vec![line("One")], 1);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "Mine ");
    stored(&mut app);
    let id = edits(&mut app)[0].id;
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_state(id, &refused).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    settle(&mut app);
    click_id(&mut app, "pending");
    click_id(&mut app, ("see-wiki-edit", id as u64));
    app.peek(|_, _| {});
    settle(&mut app);
    click_label(&mut app, "Don't send");
    settle(&mut app);
    stored(&mut app);
    assert!(edits(&mut app).is_empty());
    assert!(says_state(&mut app, "Not sent"));
    assert!(is_on_screen(&mut app, "not-sent"));
    // It covers nothing.
    app.peek(|_, _| {});
    settle(&mut app);
    let line = app.window(|window, _| window.find("not-sent").bounds());
    let first = in_editor(&mut app, |it, cx| it.text.read(cx).top_of(0).unwrap());
    assert!(
        first - line.bottom() > gpui_kit::px(30.),
        "{first} {line:?}"
    );
    let text = in_editor(&mut app, |it, cx| it.focus(cx));
    app.window(|window, cx| text.focus(window, cx));
    type_text(&mut app, "more ");
    stored(&mut app);
    assert!(edits(&mut app).is_empty());
    click_id(&mut app, "only-read");
    settle(&mut app);
    assert!(!is_editing(&mut app) && edits(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "draft-note"));
    // Other ways to open it show the line too.
    super::page_tests::with(&mut app, |shell, window, cx| {
        shell.edit_content(LIVE, window, cx)
    });
    app.peek(|_, _| {});
    settle(&mut app);
    stored(&mut app);
    assert!(is_editing(&mut app) && edits(&mut app).is_empty());
    assert!(is_on_screen(&mut app, "not-sent"));
    click_id(&mut app, "send-live");
    settle(&mut app);
    assert!(waits(&mut app).contains("Mine"));
    assert!(!is_held(&mut app));
    assert!(!is_on_screen(&mut app, "not-sent"));
    assert!(says_state(&mut app, "Saving"));
}

/// There is nothing to save, so nothing is on its way.
#[gpui_kit::test]
fn a_key_without_typing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(edits(&mut app).is_empty());
    assert!(says_state(&mut app, "Saved"));
}

/// Someone went on with the draft of a page, and then it became a live doc elsewhere.
#[gpui_kit::test]
fn becomes_a_live_doc_while_editing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let turn = |app: &mut TestApp, live: bool| {
        wiki(app, |store| {
            let page = Content {
                live,
                ..store.content(LIVE).unwrap().unwrap()
            };
            store.put_content(&[page]).unwrap();
        });
        says(app, WikiEvent::Changed(vec![LIVE]));
        settle(app);
    };
    turn(&mut app, false);
    go(&mut app, LIVE);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "Only mine ");
    click_id(&mut app, "close-editor");
    settle(&mut app);
    click_id(&mut app, "edit-draft");
    stored(&mut app);
    turn(&mut app, true);
    stored(&mut app);
    assert!(says_state(&mut app, "Not sent"));
    type_text(&mut app, "x");
    stored(&mut app);
    assert!(edits(&mut app).is_empty());
    // "Publish with a comment" is a way to send it too.
    let editor = editor(&mut app);
    app.window(|window, cx| editor.update(cx, |it, cx| it.ask_comment(window, cx)));
    settle(&mut app);
    assert!(waits(&mut app).contains("Only mine"));
}

/// Without a connection, sync says nothing about what was typed. It counts anyway, and whatever else
/// tells the editor about its page doesn't make it "Saved".
#[gpui_kit::test]
fn typed_while_sync_is_silent(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.sync_says(SyncEvent::Offline);
    go_live(&mut app);
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "Mine ");
    stored(&mut app);
    app.peek(|_, _| {});
    settle(&mut app);
    super::page_tests::with(&mut app, |shell, _, cx| {
        assert_eq!(shell.wiki_waits().count(), 1);
        for page in shell.wiki_pages() {
            page.update(cx, |page, cx| page.tell_editor(cx));
        }
    });
    settle(&mut app);
    assert!(says_state(&mut app, "Waiting"));
    // Each time that it is stored, it is another edit. The buttons are about the last one.
    type_text(&mut app, "more ");
    stored(&mut app);
    let id = edits(&mut app)[0].id;
    super::page_tests::with(&mut app, |shell, _, _| {
        let all: Vec<_> = shell.wiki_waits().map(|it| it.edit.id).collect();
        assert_eq!(all, [id]);
    });
    let known = on_page(&mut app, |page, _| page.publish.as_ref().map(|it| it.id));
    assert_eq!(known, Some(id));
}
