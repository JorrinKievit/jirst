//! The versions of a page on the screen. Confluence is made up here. What restoring and deleting
//! send is tested with the edits, in the core.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{Entity, Focusable, TestAppContext, px, test::TestWindowExt};
use jirst_core::{
    adf,
    wiki::{
        Asked, Content, Text, Version, WikiEvent,
        calls::{
            people::{Account, FORMER},
            versions::{Published, Versions},
        },
        edits::{DELETE_VERSION, RESTORE_VERSION, WikiEdit},
    },
};
use serde_json::{Value, json};

use super::{
    comparison::Comparison,
    edit::Shows,
    links::How,
    page_tests::{
        choose_command, click_id, content, follow, go, heading, line, long, on_page, open, resize,
        says, settle, text, wiki, with,
    },
    versions::Asks,
};
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press, type_text},
    testing::TestApp,
};

/// The versions that Confluence has, the oldest first, and what it was asked.
#[derive(Default)]
struct Site {
    all: Vec<(Published, Text)>,
    trouble: Option<Asked>,
    asked: Vec<String>,
}

type Made = Arc<Mutex<Site>>;

/// Of version `at`, so many hours ago.
fn moment(hours: i64) -> DateTime<Utc> {
    let now = Utc::now() - TimeDelta::hours(hours);
    // As precise as Confluence.
    DateTime::from_timestamp_millis(now.timestamp_millis()).unwrap()
}

fn one(hours: i64, by: &str, comment: &str, title: &str, blocks: Vec<Value>) -> (Published, Text) {
    let version = Version {
        number: 0,
        at: moment(hours),
    };
    let made = Published {
        version,
        by: Some(by.into()),
        comment: comment.into(),
    };
    let text = Text {
        version: Some(version),
        ..text(title, blocks, 1)
    };
    (made, text)
}

/// Gives page 2 these versions, and the copy the last one.
fn fill(app: &mut TestApp, all: Vec<(Published, Text)>) -> Made {
    let site = Made::default();
    put(app, &site, all);
    let [list, one, recent] = [site.clone(), site.clone(), site.clone()];
    let asks = Asks {
        list: Arc::new(move |_, id| {
            let mut site = list.lock().unwrap();
            site.asked.push(format!("list {id}"));
            if let Some(why) = &site.trouble {
                return Err(why.clone());
            }
            let all: Vec<_> = site.all.iter().rev().map(|it| it.0.clone()).collect();
            Ok(Versions {
                all,
                is_whole: true,
                contributors: Vec::new(),
                names: HashMap::from([("kim".into(), "Kim".into()), ("sam".into(), FORMER.into())]),
                // Confluence leaves out Sam, and the copy knows the name.
                accounts: vec![Account {
                    id: "sam".into(),
                    name: FORMER.into(),
                    is_app: false,
                    is_missing: true,
                }],
            })
        }),
        text: Arc::new(move |_, _, version| {
            let mut site = one.lock().unwrap();
            site.asked.push(format!("text {}", version.number));
            if let Some(why) = &site.trouble {
                return Err(why.clone());
            }
            let mut all = site.all.iter();
            let it = all.find(|it| it.0.version.at == version.at);
            Ok(it.map(|it| it.1.clone()))
        }),
        recent: Arc::new(move |_, _, from| {
            let mut site = recent.lock().unwrap();
            site.asked.push("recent".into());
            if let Some(why) = &site.trouble {
                return Err(why.clone());
            }
            let all = site.all.iter().rev();
            let all = all.take_while(|it| it.0.version.at >= from);
            Ok(all.cloned().collect())
        }),
    };
    with(app, |shell, _, _| {
        *shell.wiki.versions.borrow_mut() = Some(asks);
    });
    site
}

/// The same in what Confluence and the copy have.
fn put(app: &mut TestApp, site: &Made, mut all: Vec<(Published, Text)>) {
    for (at, it) in all.iter_mut().enumerate() {
        it.0.version.number = at as u64 + 1;
        it.1.version = Some(it.0.version);
    }
    let (made, text) = all.last().unwrap().clone();
    site.lock().unwrap().all = all;
    wiki(app, |store| {
        let page = Content {
            version: Some(made.version),
            changed_by: made.by.clone(),
            ..content(2, &text.title)
        };
        store.put_content(&[page]).unwrap();
        store.put_text(2, &text).unwrap();
    });
}

/// "one", then a line of Sam, then Kim changes a word.
fn three() -> Vec<(Published, Text)> {
    let first = vec![line("Old words here"), line("Stays")];
    let second = vec![line("Old words here"), line("Stays"), line("By Sam")];
    let third = vec![line("New words here"), line("Stays"), line("By Sam")];
    vec![
        one(72, "kim", "", "Long page", first),
        one(48, "sam", "Half cents", "Long page", second),
        one(24, "kim", "", "Long page", third),
    ]
}

fn start(cx: &mut TestAppContext, all: Vec<(Published, Text)>) -> (TestApp<'_>, Made) {
    let mut app = open(cx);
    resize(&mut app, 1600., 1000.);
    let site = fill(&mut app, all);
    go(&mut app, 2);
    click_id(&mut app, "page-history");
    settle(&mut app);
    (app, site)
}

fn label(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> String {
    let id = id.into();
    app.window(|window, _| {
        let it = window.try_find(id);
        it.and_then(|it| it.label().map(|it| it.to_string()))
            .unwrap_or_default()
    })
}

fn comparison(app: &mut TestApp) -> Entity<Comparison> {
    on_page(app, |page, cx| page.comparison(cx)).expect("a comparison")
}

fn lines(app: &mut TestApp) -> Vec<String> {
    let it = comparison(app);
    app.window(|_, cx| it.read(cx).lines())
}

fn whos(app: &mut TestApp) -> Vec<Option<String>> {
    let it = comparison(app);
    let all = app.window(|_, cx| it.read(cx).whos());
    // Without the time.
    let name = |it: String| it.split(',').next().unwrap().to_string();
    all.into_iter().map(|it| it.map(name)).collect()
}

fn place(app: &mut TestApp) -> Option<usize> {
    let it = comparison(app);
    app.window(|_, cx| it.read(cx).place())
}

fn row(app: &mut TestApp, row: usize) -> String {
    label(app, ("history-row", row))
}

fn waits(app: &mut TestApp) -> Vec<WikiEdit> {
    let mut all = Vec::new();
    wiki(app, |store| all = store.edits().unwrap());
    all
}

#[gpui_kit::test]
fn list_and_an_old_one(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    assert!(row(&mut app, 0).starts_with("Version 3 by Kim"));
    assert!(row(&mut app, 0).contains("current"));
    assert!(
        row(&mut app, 1).ends_with("Half cents"),
        "{}",
        row(&mut app, 1)
    );
    // Comments are about the page as it is now.
    assert!(!is_on_screen(&mut app, "page-comments"));
    // The current one can't be restored or deleted.
    assert!(label(&mut app, "history-bar").starts_with("Version 3 is what everyone reads now"));
    assert!(!is_on_screen(&mut app, "restore-version"));
    click_id(&mut app, ("history-row", 2_usize));
    let bar = label(&mut app, "history-bar");
    assert!(
        bar.starts_with("You are looking at version 1 · Kim"),
        "{bar}"
    );
    assert!(is_on_screen(&mut app, "restore-version"));
    assert!(is_on_screen(&mut app, "delete-version"));
    // And back to the page.
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "history"));
    assert!(is_on_screen(&mut app, "content-2"));
    assert!(is_on_screen(&mut app, "page-comments"));
}

#[gpui_kit::test]
fn compare_any_two(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    click_id(&mut app, "look-changes");
    // With the one before it.
    assert_eq!(label(&mut app, "compared"), "From version 2 to version 3");
    let changed = "Removed: Old. Added: New";
    assert_eq!(lines(&mut app), ["=", changed, "=", "="]);
    assert_eq!(whos(&mut app), [Some("Kim".into())]);
    // Of the first and the last, each change has its own name.
    click_id(&mut app, ("compare-with", 2_usize));
    assert_eq!(label(&mut app, "compared"), "From version 1 to version 3");
    assert_eq!(lines(&mut app), ["=", changed, "=", "Added: By Sam"]);
    assert_eq!(whos(&mut app), [Some("Kim".into()), Some("Sam".into())]);
    // The older one is always the first.
    click_id(&mut app, ("history-row", 2_usize));
    click_id(&mut app, ("compare-with", 0_usize));
    assert_eq!(label(&mut app, "compared"), "From version 1 to version 3");
}

/// Nobody is named for what can also be of someone before the four weeks.
#[gpui_kit::test]
fn who_is_not_known(cx: &mut TestAppContext) {
    let day = 24;
    let all = vec![
        one(90 * day, "kim", "", "Long page", vec![line("a")]),
        one(60 * day, "sam", "", "Long page", vec![line("a"), line("b")]),
        one(
            day,
            "kim",
            "",
            "Long page",
            vec![line("a"), line("b"), line("c")],
        ),
    ];
    let (mut app, _) = start(cx, all);
    click_id(&mut app, "look-changes");
    assert_eq!(whos(&mut app), [Some("Kim".into())]);
    click_id(&mut app, ("compare-with", 2_usize));
    assert_eq!(lines(&mut app), ["=", "=", "Added: b", "Added: c"]);
    assert_eq!(whos(&mut app), [None, None]);
}

#[gpui_kit::test]
fn room_for_the_words(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    click_id(&mut app, "look-changes");
    settle(&mut app);
    let width = app.window(|window, _| window.find(("change", 0_usize)).bounds().size.width);
    assert!(width > px(700.), "{width}");
}

#[gpui_kit::test]
fn from_change_to_change(cx: &mut TestAppContext) {
    let mut old = long(60);
    old.insert(40, line("Goes away"));
    let mut new = long(60);
    new.insert(10, line("Comes in"));
    new.push(line("At the end"));
    let all = vec![
        one(48, "kim", "", "Long page", old),
        one(24, "sam", "", "Other title", new),
    ];
    let (mut app, _) = start(cx, all);
    click_id(&mut app, "look-changes");
    let expected = [
        "Removed: Long page. Added: Other title",
        "… 9",
        "=",
        "Added: Comes in",
        "=",
        "… 28",
        "=",
        "Removed: Goes away",
        "=",
        "… 18",
        "=",
        "Added: At the end",
    ];
    assert_eq!(lines(&mut app), expected);
    assert_eq!(label(&mut app, "change-count"), "4 changes");
    press(&mut app, "n");
    press(&mut app, "n");
    assert_eq!(place(&mut app), Some(1));
    assert_eq!(label(&mut app, "change-count"), "2 of 4");
    // It comes in view, and stays there at the last one.
    for _ in 0..4 {
        press(&mut app, "n");
    }
    settle(&mut app);
    assert_eq!(place(&mut app), Some(3));
    assert!(is_in_view(&mut app, "At the end"));
    press(&mut app, "p");
    assert_eq!(place(&mut app), Some(2));
    // What is folded opens in its place.
    press(&mut app, "home");
    settle(&mut app);
    click_id(&mut app, ("unfold", 1_usize));
    assert_eq!(lines(&mut app).len(), expected.len() + 8);
    press(&mut app, "home");
    settle(&mut app);
    assert!(is_in_view(&mut app, "Other title"));
}

fn is_in_view(app: &mut TestApp, words: &str) -> bool {
    app.window(|window, _| {
        let room = window.find("comparison").bounds();
        let all = (0..80_usize).filter_map(|at| window.try_find(("change", at)));
        // Those just out of view are drawn too.
        let all = all.filter(|it| room.contains(&it.bounds().center()));
        let mut all = all.filter_map(|it| it.label().map(|it| it.to_string()));
        all.any(|it| it.contains(words))
    })
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    click_id(&mut app, ("history-row", 2_usize));
    click_id(&mut app, ("compare-with", 0_usize));
    assert!(label(&mut app, ("change", 1_usize)).starts_with("Removed: Old. Added: New"));
    let added = label(&mut app, ("change", 3_usize));
    assert!(added.starts_with("Added: By Sam. By Sam, "), "{added}");
    // Next to each other too.
    click_id(&mut app, "beside");
    assert_eq!(label(&mut app, ("change", 3_usize)), added);
    // Words that came or went have a line below or through them, not only another colour.
    app.window(|_, cx| {
        let look = |change| {
            let marks = adf::Marks {
                change: Some(change),
                ..adf::Marks::default()
            };
            crate::panel::rich_text::marks(&marks, cx).style
        };
        assert!(look(adf::Changed::Added).underline.is_some());
        assert!(look(adf::Changed::Removed).strikethrough.is_some());
    });
}

#[gpui_kit::test]
fn only_a_setting_changed(cx: &mut TestAppContext) {
    let mut low = heading("Part");
    low["attrs"]["level"] = json!(4);
    let all = vec![
        one(48, "kim", "", "Long page", vec![heading("Part"), line("a")]),
        one(24, "kim", "", "Long page", vec![low, line("a")]),
        one(12, "kim", "", "Long page", vec![heading("Part"), line("a")]),
    ];
    let (mut app, _) = start(cx, all);
    click_id(&mut app, ("history-row", 1_usize));
    click_id(&mut app, "look-changes");
    let changed = "Changed: the level of the heading";
    assert_eq!(lines(&mut app), ["=", changed, "="]);
    // And nothing at all says so.
    click_id(&mut app, ("history-row", 2_usize));
    click_id(&mut app, ("compare-with", 0_usize));
    assert!(is_on_screen(&mut app, "no-difference"));
}

#[gpui_kit::test]
fn draft_against_published(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    press(&mut app, "escape");
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "Very ");
    // In the editor, before anything is stored.
    let editor = on_page(&mut app, |page, _| page.editor.clone()).unwrap();
    app.window(|window, cx| editor.update(cx, |it, cx| it.show_my_changes(window, cx)));
    settle(&mut app);
    assert!(app.window(|_, cx| matches!(editor.read(cx).shows, Shows::Changes(_))));
    assert_eq!(lines(&mut app)[1], "Added: Very");
    press(&mut app, "n");
    assert_eq!(place(&mut app), Some(0));
    let width = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().size.width)
    };
    assert_eq!(width(&mut app, "comparison"), width(&mut app, "page"));
    // Escape goes back to the text, and the same from the preview.
    press(&mut app, "escape");
    settle(&mut app);
    let is_editor =
        |app: &mut TestApp| app.window(|_, cx| matches!(editor.read(cx).shows, Shows::Editor));
    assert!(is_editor(&mut app));
    click_id(&mut app, "preview");
    settle(&mut app);
    assert!(!is_editor(&mut app));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(is_editor(&mut app));
    click_id(&mut app, "close-editor");
    settle(&mut app);
    // And in the history, on top.
    click_id(&mut app, "page-history");
    settle(&mut app);
    assert_eq!(row(&mut app, 0), "Your draft");
    click_id(&mut app, "look-changes");
    assert_eq!(label(&mut app, "compared"), "From version 3 to your draft");
    assert_eq!(lines(&mut app)[1], "Added: Very");
    assert_eq!(whos(&mut app), [Some("You".into())]);
    // With an older one, each change has who made it.
    click_id(&mut app, ("compare-with", 2_usize));
    assert_eq!(
        lines(&mut app)[1],
        "Removed: Old. Added: Very New",
        "{:?}",
        lines(&mut app)
    );
    assert_eq!(whos(&mut app).len(), 1);
}

#[gpui_kit::test]
fn delete_renumbers(cx: &mut TestAppContext) {
    let (mut app, site) = start(cx, three());
    click_id(&mut app, "look-changes");
    press(&mut app, "n");
    let before = comparison(&mut app);
    // Someone deletes the first one.
    let mut all = three_of(&site);
    all.remove(0);
    put(&mut app, &site, all);
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    assert_eq!(label(&mut app, "compared"), "From version 1 to version 2");
    // It is the same one, in the same place.
    assert!(comparison(&mut app) == before);
    assert_eq!(place(&mut app), Some(0));
    assert!(row(&mut app, 0).starts_with("Version 2 by Kim"));

    // The one that shows goes itself.
    click_id(&mut app, ("history-row", 1_usize));
    let mut all = three_of(&site);
    all.remove(0);
    put(&mut app, &site, all);
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    assert!(label(&mut app, "history-bar").starts_with("Version 1 is what everyone reads now"));
}

fn three_of(site: &Made) -> Vec<(Published, Text)> {
    site.lock().unwrap().all.clone()
}

#[gpui_kit::test]
fn restore_from_the_screen(cx: &mut TestAppContext) {
    let (mut app, site) = start(cx, three());
    click_id(&mut app, ("history-row", 2_usize));
    click_id(&mut app, "restore-version");
    assert!(has_label(&mut app, "Comment"));
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "history"));
    let edits = waits(&mut app);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].step, RESTORE_VERSION);
    assert_eq!(edits[0].version().unwrap().number, 1);
    let message = edits[0].data["message"].as_str().unwrap();
    assert!(message.starts_with("Restored version 1 from "), "{message}");
    assert_eq!(label(&mut app, "version-state"), "Restoring");

    // It arrives while this person has scrolled down: nothing to press.
    let mut all = three_of(&site);
    let back = all[0].1.clone();
    all.push((all[0].0.clone(), back));
    all[3].0.version.at = moment(0);
    put(&mut app, &site, all);
    wiki(&mut app, |store| {
        store.drop_edit(edits[0].id).unwrap().unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    assert!(!is_on_screen(&mut app, "page-changed"));
    assert!(!is_on_screen(&mut app, "version-state"));
    let words = on_page(&mut app, |page, _| page.words);
    assert_eq!(words, 4);
    // What someone else does after that is news as always.
    assert!(!on_page(&mut app, |page, _| page.is_own));
}

#[gpui_kit::test]
fn delete_from_the_screen(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    click_id(&mut app, ("history-row", 1_usize));
    click_id(&mut app, "delete-version");
    assert!(waits(&mut app).is_empty());
    click_id(&mut app, "ok");
    settle(&mut app);
    let edits = waits(&mut app);
    assert_eq!(edits[0].step, DELETE_VERSION);
    assert_eq!(edits[0].version().unwrap().number, 2);
    // The list says so until Confluence did it, and it can still be stopped.
    assert!(
        row(&mut app, 1).contains("Deleting"),
        "{}",
        row(&mut app, 1)
    );
    click_id(&mut app, "version-state");
    click_label(&mut app, "Don't delete it");
    settle(&mut app);
    assert!(waits(&mut app).is_empty());
    assert!(!is_on_screen(&mut app, "version-state"));
    assert!(!row(&mut app, 1).contains("Deleting"));
}

#[gpui_kit::test]
fn five_hundred_versions(cx: &mut TestAppContext) {
    let all = (0..500).map(|at| {
        let words = line(&format!("Text {at}"));
        one(1000 - at, "kim", "", "Long page", vec![words])
    });
    let (mut app, site) = start(cx, all.collect());
    let drawn = app.window(|window, _| {
        let all = (0..500_usize).filter(|at| window.try_find(("history-row", *at)).is_some());
        all.count()
    });
    assert!((5..60).contains(&drawn), "{drawn}");
    // One stop for Tab, and all of them with keys. Only what someone opens is asked.
    press(&mut app, "end");
    press(&mut app, "up");
    press(&mut app, "enter");
    settle(&mut app);
    let bar = label(&mut app, "history-bar");
    assert!(bar.starts_with("You are looking at version 2 "), "{bar}");
    let asked = site.lock().unwrap().asked.clone();
    assert_eq!(asked, ["list 2", "text 2"]);
    press(&mut app, "home");
    press(&mut app, "down");
    press(&mut app, "shift-enter");
    settle(&mut app);
    assert_eq!(label(&mut app, "compared"), "From version 2 to version 499");
}

#[gpui_kit::test]
fn without_a_connection(cx: &mut TestAppContext) {
    let (mut app, site) = start(cx, three());
    site.lock().unwrap().trouble = Some(Asked::Offline);
    // What was published last is here, an old one isn't.
    assert!(is_on_screen(&mut app, "history-bar"));
    click_id(&mut app, ("history-row", 1_usize));
    assert_eq!(
        label(&mut app, "no-version-text"),
        "Can't reach Confluence."
    );
    site.lock().unwrap().trouble = None;
    click_id(&mut app, "ask-text-again");
    assert!(!is_on_screen(&mut app, "no-version-text"));
    // It stays for as long as the history is open.
    site.lock().unwrap().trouble = Some(Asked::Offline);
    click_id(&mut app, ("history-row", 0_usize));
    click_id(&mut app, ("history-row", 1_usize));
    assert!(!is_on_screen(&mut app, "no-version-text"));
    // And no list at all.
    click_id(&mut app, "close-history");
    click_id(&mut app, "page-history");
    assert_eq!(label(&mut app, "no-versions"), "Can't reach Confluence.");
    site.lock().unwrap().trouble = None;
    click_id(&mut app, "ask-versions-again");
    assert!(is_on_screen(&mut app, ("history-row", 0_usize)));
}

#[gpui_kit::test]
fn link_to_a_version(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    press(&mut app, "escape");
    go(&mut app, 4);
    let url = "https://example.atlassian.net/wiki/pages/viewpage.action?pageId=2&pageVersion=2";
    follow(&mut app, url, How::Here);
    settle(&mut app);
    let bar = label(&mut app, "history-bar");
    assert!(bar.starts_with("You are looking at version 2"), "{bar}");
    // One that is gone says so and shows the newest.
    follow(
        &mut app,
        &url.replace("pageVersion=2", "pageVersion=9"),
        How::Here,
    );
    settle(&mut app);
    assert!(label(&mut app, "history-bar").starts_with("Version 3"));
    // A plain link to the page is about the page.
    go(&mut app, 2);
    assert!(!is_on_screen(&mut app, "history"));
}

#[gpui_kit::test]
fn narrow_and_only_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let mut all = three();
    for (_, text) in &mut all {
        let blocks = vec![heading("One"), line("Words"), heading("Two")];
        text.doc = super::page_tests::text("Long page", blocks, 1).doc;
    }
    fill(&mut app, all);
    go(&mut app, 2);
    resize(&mut app, 720., 640.);
    assert!(is_on_screen(&mut app, "on-this-page-button"));
    choose_command(&mut app, "Version history of this page");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "on-this-page-button"));
    // First the list, then the one that someone opens.
    assert!(is_on_screen(&mut app, "history-list"));
    assert!(!is_on_screen(&mut app, "history-bar"));
    press(&mut app, "down");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "history-list"));
    assert!(is_on_screen(&mut app, "history-bar"));
    assert!(on_page(&mut app, |page, _| page.history.is_some()));
    click_id(&mut app, "all-versions");
    assert!(is_on_screen(&mut app, "history-list"));
    press(&mut app, "down");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(label(&mut app, "history-bar").contains("version 1"));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "history"));
}

/// A link opens the text at once, but without a list the screen says why there is none.
#[gpui_kit::test]
fn narrow_link_without_a_connection(cx: &mut TestAppContext) {
    let (mut app, site) = start(cx, three());
    press(&mut app, "escape");
    resize(&mut app, 720., 640.);
    go(&mut app, 4);
    site.lock().unwrap().trouble = Some(Asked::Offline);
    let url = "https://example.atlassian.net/wiki/pages/viewpage.action?pageId=2&pageVersion=2";
    follow(&mut app, url, How::Here);
    settle(&mut app);
    assert_eq!(label(&mut app, "no-versions"), "Can't reach Confluence.");
    site.lock().unwrap().trouble = None;
    click_id(&mut app, "ask-versions-again");
    settle(&mut app);
    assert!(label(&mut app, "history-bar").contains("version 2"));
}

/// The buttons beside the list have keys of their own.
#[gpui_kit::test]
fn close_with_enter(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    resize(&mut app, 720., 640.);
    settle(&mut app);
    // The one before the list.
    press(&mut app, "shift-tab");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "history"));
}

#[gpui_kit::test]
fn below_something_long(cx: &mut TestAppContext) {
    let cell = |at: usize| {
        let cell =
            json!({"type": "tableCell", "attrs": {}, "content": [line(&format!("Row {at}"))]});
        json!({"type": "tableRow", "content": [cell]})
    };
    let table =
        json!({"type": "table", "attrs": {}, "content": (0..60).map(cell).collect::<Vec<_>>()});
    let blocks = |last: &str| vec![line("Start"), table.clone(), line(last), line("End")];
    let all = vec![
        one(48, "kim", "", "Long page", blocks("Old words")),
        one(24, "sam", "", "Long page", blocks("New words")),
    ];
    let (mut app, _) = start(cx, all);
    resize(&mut app, 1280., 640.);
    click_id(&mut app, "look-changes");
    press(&mut app, "n");
    settle(&mut app);
    assert_eq!(place(&mut app), Some(0));
    assert!(is_in_view(&mut app, "Added: New"), "{:?}", lines(&mut app));
    // Also at the last one, after scrolling away.
    press(&mut app, "home");
    settle(&mut app);
    assert!(!is_in_view(&mut app, "Added: New"));
    press(&mut app, "n");
    settle(&mut app);
    assert!(is_in_view(&mut app, "Added: New"));
}

/// From one comparison to the next.
#[gpui_kit::test]
fn goes_along_to_the_next(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    click_id(&mut app, "look-changes");
    click_id(&mut app, "beside");
    let has_keyboard = |app: &mut TestApp| {
        let it = comparison(app);
        app.window(|window, cx| it.focus_handle(cx).is_focused(window))
    };
    press(&mut app, "n");
    assert!(has_keyboard(&mut app));
    // Another one takes its place, and the keyboard and the look go along.
    let first = comparison(&mut app);
    let history = on_page(&mut app, |page, _| page.history.clone()).unwrap();
    app.window(|window, cx| {
        history.update(cx, |it, cx| {
            let which = it.at_row(2).unwrap();
            it.compare_with(which, window, cx)
        })
    });
    settle(&mut app);
    let second = comparison(&mut app);
    assert!(first != second);
    assert!(has_keyboard(&mut app));
    assert!(app.window(|_, cx| second.read(cx).is_beside));
    // A click beside the texts leaves the keyboard in the list or the text.
    click_id(&mut app, "history-title");
    settle(&mut app);
    assert!(has_keyboard(&mut app));
    // The oldest has nothing to compare with, and says so.
    click_id(&mut app, ("history-row", 2_usize));
    assert!(is_on_screen(&mut app, "first-version"));
    click_id(&mut app, "look-text");
    assert!(!is_on_screen(&mut app, "first-version"));
}

/// Nothing of a page that someone may not see stays, also not its old versions.
#[gpui_kit::test]
fn page_goes_away(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    wiki(&mut app, |store| {
        store.remove(&[2]).unwrap();
    });
    says(&mut app, WikiEvent::Gone(vec![2]));
    assert!(!is_on_screen(&mut app, "history"));
}

#[gpui_kit::test]
fn conflict_choices(cx: &mut TestAppContext) {
    let first = vec![line("First"), line("Second")];
    let (mut app, site) = start(cx, vec![one(24, "kim", "", "Long page", first)]);
    press(&mut app, "escape");
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "My ");
    press(&mut app, "down");
    press(&mut app, "home");
    type_text(&mut app, "My ");
    app.wait(std::time::Duration::from_millis(1100));
    let mut all = three_of(&site);
    let theirs = vec![line("First of Sam"), line("Second of Sam")];
    all.push(one(0, "sam", "", "Long page", theirs));
    put(&mut app, &site, all);
    says(&mut app, WikiEvent::Changed(vec![2]));
    app.wait(std::time::Duration::from_millis(1100));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "conflict"));
    // What Sam changed.
    click_id(&mut app, "show-news");
    assert!(lines(&mut app).iter().any(|it| it == "Added: of Sam"));
    click_id(&mut app, "preview");
    let editor = on_page(&mut app, |page, _| page.editor.clone()).unwrap();
    app.window(|window, cx| editor.update(cx, |it, cx| it.solve(window, cx)));
    settle(&mut app);
    let count = (0..9_usize).filter(|at| is_on_screen(&mut app, ("question", *at)));
    let count = count.count();
    assert_eq!(count, 2);
    // The button waits for every place.
    click_id(&mut app, "use-answers");
    assert!(is_on_screen(&mut app, "questions"));
    for at in 1..count {
        click_id(&mut app, ("keep-theirs", at));
    }
    click_id(&mut app, ("write-own", 0_usize));
    press(&mut app, "secondary-a");
    type_text(&mut app, "Of us both");
    // Escape asks before that is gone.
    press(&mut app, "escape");
    settle(&mut app);
    click_label(&mut app, "Go on writing");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "questions"));
    // Sam publishes again before the answers are used. What I wrote stays, for the new question.
    let mut all = three_of(&site);
    let theirs = vec![line("First again of Sam"), line("Second of Sam")];
    all.push(one(-1, "sam", "", "Long page", theirs));
    put(&mut app, &site, all);
    click_id(&mut app, "use-answers");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "questions"));
    assert!(label(&mut app, "answers-trouble").starts_with("This changed by now"));
    assert!(has_label(&mut app, "Your text for this place"));
    let is_off = |app: &mut TestApp| {
        app.window(|window, _| window.find("use-answers").disabled() == Some(true))
    };
    let count = (0..9_usize).filter(|at| is_on_screen(&mut app, ("question", *at)));
    for at in 1..count.count() {
        click_id(&mut app, ("keep-theirs", at));
    }
    assert!(!is_off(&mut app));
    click_id(&mut app, "use-answers");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "questions"));
    assert!(!is_on_screen(&mut app, "conflict"));
    let words = app.window(|_, cx| {
        let editor = editor.read(cx);
        adf::plain(&editor.text.read(cx).document().unwrap_or_default())
    });
    assert_eq!(words.trim(), "Of us both Second of Sam");
}

/// Someone publishes while the comment is typed. That version wasn't on the screen.
#[gpui_kit::test]
fn restore_goes_by_what_was_seen(cx: &mut TestAppContext) {
    let (mut app, site) = start(cx, three());
    let seen = three_of(&site)[2].0.version.at;
    click_id(&mut app, ("history-row", 2_usize));
    click_id(&mut app, "restore-version");
    settle(&mut app);
    let mut all = three_of(&site);
    all.push(one(0, "sam", "", "Long page", vec![line("Of Sam")]));
    put(&mut app, &site, all);
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    click_id(&mut app, "restore-now");
    settle(&mut app);
    let edits = waits(&mut app);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].data["seen"], json!(seen));
}

#[gpui_kit::test]
fn page_that_someone_can_only_read(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, three());
    wiki(&mut app, |store| {
        let page = store.content(2).unwrap().unwrap();
        let page = Content {
            operations: Some(vec!["read".into()]),
            ..page
        };
        store.put_content(&[page]).unwrap();
    });
    click_id(&mut app, ("history-row", 2_usize));
    click_id(&mut app, "restore-version");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "restore-now"));
    // Trying to edit leaves the history open.
    press(&mut app, "e");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "history"));
    assert!(waits(&mut app).is_empty());
}

/// The editor with a conflict in each of these places, and the questions open.
fn two_places<'a>(cx: &'a mut TestAppContext) -> (TestApp<'a>, Made) {
    let first = vec![line("First"), line("Second")];
    let (mut app, site) = start(cx, vec![one(24, "kim", "", "Long page", first)]);
    press(&mut app, "escape");
    press(&mut app, "e");
    settle(&mut app);
    type_text(&mut app, "My ");
    press(&mut app, "down");
    press(&mut app, "home");
    type_text(&mut app, "My ");
    app.wait(std::time::Duration::from_millis(1100));
    sam_publishes(&mut app, &site, &["First of Sam", "Second of Sam"], 0);
    says(&mut app, WikiEvent::Changed(vec![2]));
    app.wait(std::time::Duration::from_millis(1100));
    settle(&mut app);
    click_id(&mut app, "solve");
    settle(&mut app);
    (app, site)
}

fn sam_publishes(app: &mut TestApp, site: &Made, words: &[&str], hours: i64) {
    let mut all = three_of(site);
    let theirs = words.iter().map(|it| line(it)).collect();
    all.push(one(hours, "sam", "", "Long page", theirs));
    put(app, site, all);
}

fn questions(app: &mut TestApp) -> usize {
    let all = (0..9_usize).filter(|at| is_on_screen(app, ("question", *at)));
    all.count()
}

/// The copy takes nothing. The questions stay with what someone wrote.
#[gpui_kit::test]
fn answers_not_stored(cx: &mut TestAppContext) {
    let (mut app, _) = two_places(cx);
    for at in 1..questions(&mut app) {
        click_id(&mut app, ("keep-theirs", at));
    }
    click_id(&mut app, ("write-own", 0_usize));
    press(&mut app, "secondary-a");
    type_text(&mut app, "Of us both");
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    click_id(&mut app, "use-answers");
    settle(&mut app);
    assert_eq!(label(&mut app, "answers-trouble"), super::edit::NOT_NOW);
    assert!(has_label(&mut app, "Your text for this place"));
    with(&mut app, |shell, _, _| shell.wiki.copy.open_again());
    click_id(&mut app, "use-answers");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "questions"));
    let editor = on_page(&mut app, |page, _| page.editor.clone()).unwrap();
    let words = app
        .window(|_, cx| adf::plain(&editor.read(cx).text.read(cx).document().unwrap_or_default()));
    assert!(words.contains("Of us both"), "{words}");
}

/// Sam puts back what was there, so there is no question any more. The text can still be copied.
#[gpui_kit::test]
fn own_text_without_a_question(cx: &mut TestAppContext) {
    let (mut app, site) = two_places(cx);
    click_id(&mut app, ("write-own", 0_usize));
    press(&mut app, "secondary-a");
    type_text(&mut app, "Of us both");
    for at in 1..questions(&mut app) {
        click_id(&mut app, ("keep-mine", at));
    }
    sam_publishes(&mut app, &site, &["First", "Second"], -1);
    click_id(&mut app, "use-answers");
    settle(&mut app);
    assert_eq!(questions(&mut app), 0);
    assert!(!is_on_screen(&mut app, "use-answers"));
    click_id(&mut app, ("copy-own", 0_usize));
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.unwrap().trim(), "Of us both");
    // It doesn't go without a question.
    click_id(&mut app, "cancel");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "questions"));
    click_label(&mut app, "Throw away");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "questions"));
}

/// What someone types while the answers are on their way isn't in them.
#[gpui_kit::test]
fn typed_after_the_answers(cx: &mut TestAppContext) {
    let (mut app, _) = two_places(cx);
    for at in 1..questions(&mut app) {
        click_id(&mut app, ("keep-theirs", at));
    }
    click_id(&mut app, ("write-own", 0_usize));
    press(&mut app, "secondary-a");
    type_text(&mut app, "Of us both");
    app.window(|window, cx| {
        let field = window.focused(cx);
        window.click("use-answers", cx);
        if let Some(field) = field {
            field.focus(window, cx);
        }
    });
    app.window(|window, cx| window.input(" and more", cx));
    settle(&mut app);
    assert!(label(&mut app, "answers-trouble").starts_with("Your answers are used"));
    click_id(&mut app, ("copy-own", 0_usize));
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.unwrap().trim(), "Of us both and more");
}

/// Of a title: without words the answers can't be used.
#[gpui_kit::test]
fn own_title(cx: &mut TestAppContext) {
    let (mut app, site) = start(cx, three());
    press(&mut app, "escape");
    press(&mut app, "e");
    settle(&mut app);
    let editor = on_page(&mut app, |page, _| page.editor.clone()).unwrap();
    app.window(|window, cx| {
        editor
            .read(cx)
            .title
            .clone()
            .focus_handle(cx)
            .focus(window, cx)
    });
    type_text(&mut app, "Mine ");
    app.wait(std::time::Duration::from_millis(1100));
    let mut all = three_of(&site);
    let words = vec![line("New words here"), line("Stays"), line("By Sam")];
    all.push(one(0, "sam", "", "Title of Sam", words));
    put(&mut app, &site, all);
    says(&mut app, WikiEvent::Changed(vec![2]));
    app.wait(std::time::Duration::from_millis(1100));
    settle(&mut app);
    click_id(&mut app, "solve");
    settle(&mut app);
    click_id(&mut app, ("write-own", 0_usize));
    let is_off = |app: &mut TestApp| {
        app.window(|window, _| window.find("use-answers").disabled() == Some(true))
    };
    assert!(!is_off(&mut app));
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    assert!(is_off(&mut app));
    type_text(&mut app, "Of us both");
    assert!(!is_off(&mut app));
    click_id(&mut app, "use-answers");
    settle(&mut app);
    let title = app.window(|_, cx| editor.read(cx).title.read(cx).line().to_string());
    assert_eq!(title, "Of us both");
}
