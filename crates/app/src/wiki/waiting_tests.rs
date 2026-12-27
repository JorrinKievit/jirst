use gpui_kit::TestAppContext;
use jirst_core::{
    sync::SyncEvent,
    wiki::{
        Content, Extras, Store, WikiEvent,
        editing::Writing,
        edits::{Why, WikiState},
    },
};

use super::{super::page_tests::*, *};
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press},
    testing::TestApp,
};

fn change(app: &mut TestApp, act: impl FnOnce(&mut Store)) {
    wiki(app, act);
    says(app, WikiEvent::Edits);
    settle(app);
}

/// Long ago, because the status bar says nothing about what was just made.
fn long_ago() -> DateTime<Utc> {
    Utc::now() - chrono::TimeDelta::minutes(5)
}

fn with_star(id: u64, title: &str) -> Content {
    Content {
        extras: Some(Extras::default()),
        ..content(id, title)
    }
}

fn publish_mine(store: &mut Store, id: u64, words: &str) {
    let mine = text("Mine", vec![line(words)], 1);
    let (mut writing, _) = Writing::open(store, id).unwrap().unwrap();
    writing.store(store, &mine, Utc::now()).unwrap();
    store.publish(id, "", long_ago()).unwrap().unwrap();
}

fn pending(app: &mut TestApp) -> Option<String> {
    with(app, |shell, _, _| shell.pending_words())
}

fn steps(app: &mut TestApp) -> Vec<(String, bool)> {
    wiki(app, |store| {
        let all = store.edits().unwrap().into_iter();
        all.map(|it| (it.step, matches!(it.state, WikiState::Waiting)))
            .collect()
    })
}

fn row(app: &mut TestApp, step: &str) -> i64 {
    wiki(app, |store| {
        let mut all = store.edits().unwrap().into_iter();
        all.find(|it| it.step == step).unwrap().id
    })
}

#[gpui_kit::test]
fn counts_both_sides(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.sync_says(SyncEvent::Offline);
    assert_eq!(pending(&mut app), None);
    change(&mut app, |store| {
        store.put_content(&[with_star(3, "Links")]).unwrap();
        let _ = store.star(3, true, long_ago()).unwrap().unwrap();
        publish_mine(store, 2, "Words of mine");
    });
    assert_eq!(pending(&mut app).as_deref(), Some("2 edits pending"));
    click_id(&mut app, "pending");
    let label = "Links, Your star. Waiting for a connection";
    assert!(has_label(&mut app, label));
    assert!(has_label(
        &mut app,
        "Long page, Publish your changes. Waiting for a connection"
    ));
    // From there to the page.
    click_label(&mut app, "Open Links");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(3));
    assert!(!has_label(&mut app, label));
}

/// Of a refused star the list says why too, also of one of a space.
#[gpui_kit::test]
fn refused_and_again(cx: &mut TestAppContext) {
    let mut app = open(cx);
    change(&mut app, |store| {
        let space = store.space(7).unwrap().unwrap();
        let space = jirst_core::wiki::Space {
            starred: Some(false),
            ..space
        };
        store.put_spaces(&[space]).unwrap();
        let _ = store.star_space(7, true, long_ago()).unwrap().unwrap();
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(7, &refused, None).unwrap();
    });
    let said = "1 edit pending, 1 needs you";
    assert_eq!(pending(&mut app).as_deref(), Some(said));
    click_id(&mut app, "pending");
    let why = "Confluence refused this: Confluence doesn't allow you to change this";
    assert!(has_label(
        &mut app,
        &format!("People, The star of this space. {why}")
    ));
    let id = row(&mut app, "star space") as u64;
    click_id(&mut app, ("retry-wiki-edit", id));
    assert_eq!(steps(&mut app), [("star space".into(), true)]);
    // The keyboard stays in the list.
    assert!(is_on_screen(&mut app, ("wiki-edit", id)));
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, ("wiki-edit", id)));
    click_id(&mut app, "pending");
    click_id(&mut app, ("drop-wiki-edit", id));
    assert!(steps(&mut app).is_empty());
    assert_eq!(pending(&mut app), None);
}

#[gpui_kit::test]
fn publish_that_needs_me(cx: &mut TestAppContext) {
    let mut app = open(cx);
    change(&mut app, |store| {
        publish_mine(store, 2, "Words of mine");
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(2, &refused, None).unwrap();
    });
    click_id(&mut app, "pending");
    let id = row(&mut app, "publish") as u64;
    click_id(&mut app, ("copy-wiki-edit", id));
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.unwrap().trim(), "# Mine\n\nWords of mine");
    // Its page has the questions.
    click_id(&mut app, ("see-wiki-edit", id));
    settle(&mut app);
    assert_eq!(main(&mut app), Some(2));
    assert!(is_on_screen(&mut app, "retry-publish"));
}

/// What someone wrote is nowhere else, so that asks first.
#[gpui_kit::test]
fn discards_a_comment(cx: &mut TestAppContext) {
    let mut app = open(cx);
    change(&mut app, |store| {
        let doc = text("", vec![line("My comment")], 1).doc;
        store
            .add_comment(2, &doc, None, long_ago())
            .unwrap()
            .unwrap();
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(2, &refused, None).unwrap();
    });
    click_id(&mut app, "pending");
    let id = row(&mut app, "comment") as u64;
    click_id(&mut app, ("drop-wiki-edit", id));
    assert_eq!(steps(&mut app).len(), 1);
    click_id(&mut app, "ok");
    assert!(steps(&mut app).is_empty());
}

/// Someone else changed it too, and the row doesn't show either text.
#[gpui_kit::test]
fn asks_before_a_text_in_conflict_goes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    change(&mut app, |store| {
        let doc = text("", vec![line("My comment")], 1).doc;
        store
            .add_comment(2, &doc, None, long_ago())
            .unwrap()
            .unwrap();
        let mut edit = store.edits().unwrap().remove(0);
        edit.data["theirs"] = doc;
        store.stand_in_data(edit.id, &edit.data).unwrap();
        store.stand_in_state(edit.id, &WikiState::Conflict).unwrap();
    });
    click_id(&mut app, "pending");
    let id = row(&mut app, "comment") as u64;
    click_id(&mut app, ("drop-wiki-edit", id));
    assert_eq!(steps(&mut app).len(), 1);
    click_id(&mut app, "ok");
    assert!(steps(&mut app).is_empty());
}

/// So does the description of a space. The others are in `asks_before_typing_goes`.
#[gpui_kit::test]
fn asks_before_typed_values_go(cx: &mut TestAppContext) {
    let mut app = open(cx);
    change(&mut app, |store| {
        let to = jirst_core::wiki::edits::SpaceChange {
            description: Some("All that I typed".into()),
            ..Default::default()
        };
        let _ = store.change_space(7, &to, long_ago()).unwrap().unwrap();
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(7, &refused, None).unwrap();
    });
    click_id(&mut app, "pending");
    let id = row(&mut app, "space") as u64;
    click_id(&mut app, ("drop-wiki-edit", id));
    assert_eq!(steps(&mut app).len(), 1);
    click_id(&mut app, "ok");
    assert!(steps(&mut app).is_empty());
}

#[test]
fn asks_before_typing_goes() {
    let theirs = serde_json::json!({"theirs": {"type": "doc"}});
    for step in [
        "comment",
        "edit comment",
        "add entries",
        "change entries",
        "make space",
        "make",
        "rename",
    ] {
        let mut edit = WikiEdit::stand_in(step);
        assert!(asks_first(&edit).is_some(), "{step}");
        (edit.state, edit.data) = (WikiState::Conflict, theirs.clone());
        assert!(asks_first(&edit).is_some(), "{step} in conflict");
    }
    let mut edit = WikiEdit::stand_in("rename");
    edit.state = WikiState::Conflict;
    edit.data = serde_json::json!({"theirs": "Of Sam"});
    assert!(asks_first(&edit).is_none());
    assert!(asks_first(&WikiEdit::stand_in("star")).is_none());
}

/// Both titles are there to choose from.
#[gpui_kit::test]
fn titles_in_conflict(cx: &mut TestAppContext) {
    let mut app = open(cx);
    change(&mut app, |store| {
        let _ = store.rename(3, "Mine", long_ago()).unwrap();
        let mut edit = store.edits().unwrap().remove(0);
        edit.data["theirs"] = "Of Sam".into();
        store.stand_in_data(edit.id, &edit.data).unwrap();
        store.stand_in_state(edit.id, &WikiState::Conflict).unwrap();
    });
    click_id(&mut app, "pending");
    let label = "Links, Change the title. In Confluence this is “Of Sam” by now";
    assert!(has_label(&mut app, label));
}

/// Every step of the core has words of its own.
#[test]
fn words_for_every_step() {
    for step in jirst_core::wiki::edits::all_steps() {
        let edit = WikiEdit::stand_in(step);
        assert_ne!(what(&edit), "A change", "{step}");
    }
}

/// More than anyone goes through is only counted.
#[gpui_kit::test]
fn many(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.sync_says(SyncEvent::Offline);
    change(&mut app, |store| {
        let all: Vec<_> = (100..220).map(|id| with_star(id, "One of many")).collect();
        store.put_content(&all).unwrap();
        for id in 100..220 {
            let _ = store.star(id, true, long_ago()).unwrap().unwrap();
        }
    });
    assert_eq!(pending(&mut app).as_deref(), Some("120 edits pending"));
    click_id(&mut app, "pending");
    assert!(has_label(&mut app, "And 20 more of Confluence"));
}

/// More people would see it, and the list opens the question.
#[gpui_kit::test]
fn asks_in_the_tree(cx: &mut TestAppContext) {
    let mut app = open(cx);
    change(&mut app, |store| {
        store
            .trash(&[4], &Default::default(), long_ago())
            .unwrap()
            .unwrap();
        store.stand_in_answer(4, &WikiState::Asks, None).unwrap();
    });
    click_id(&mut app, "pending");
    let id = row(&mut app, "trash") as u64;
    click_id(&mut app, ("retry-wiki-edit", id));
    // Nobody more can see it here, so there is nothing to ask any more.
    assert!(!is_on_screen(&mut app, ("wiki-edit", id)));
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert!(said.contains("doesn't wait for you any more"), "{said}");
}
