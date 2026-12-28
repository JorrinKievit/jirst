//! Macros in a page, in the whole window.

use std::sync::{Arc, Mutex};

use chrono::TimeDelta;
use gpui_kit::{
    MouseButton, TestAppContext, VisualTestContext,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::wiki::{
    Comment, Content, Extras, FileOf, Task as ActionItem, WikiEvent,
    edits::{Why, WikiState},
    macros::{Reach, keep, kept},
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{TO_DO, changed, has_label, is_on_screen, item, news, press, store, type_text},
    testing::TestApp,
    wiki::{
        action_tests::Made,
        links::{How, Link},
        media::AskFiles,
        media_tests::{Fake, file, png},
        page::{PageView, Where},
        page_files::FilesPage,
        page_tests::{
            at, click_id, content, follow, go, heading, line, long, main, on_page, open, resize,
            says, scroll_to, settle, text, top, version, wiki, with,
        },
    },
};

const PAGE: u64 = 9;

fn makro(key: &str, params: &[(&str, &str)]) -> Value {
    let params = params
        .iter()
        .map(|(name, value)| (name.to_string(), json!({"value": value})));
    let params: serde_json::Map<String, Value> = params.collect();
    json!({"type": "extension", "attrs": {
        "extensionType": "com.atlassian.confluence.macro.core",
        "extensionKey": key,
        "parameters": {"macroParams": params, "macroMetadata": {"title": format!("The {key}")}}}})
}

fn with_body(mut node: Value, body: Value) -> Value {
    node["type"] = "bodiedExtension".into();
    node["content"] = body;
    node
}

/// Opens page 9 with this text, below the overview.
fn show(app: &mut TestApp, blocks: Vec<Value>) {
    wiki(app, |store| {
        store.put_content(&[content(PAGE, "With macros")]).unwrap();
        store
            .put_text(PAGE, &text("With macros", blocks, 1))
            .unwrap();
    });
    go(app, PAGE);
    settle(app);
}

fn below(id: u64, title: &str, parent: u64) -> Content {
    Content {
        parent: Some(parent),
        ..content(id, title)
    }
}

fn put(app: &mut TestApp, all: &[Content]) {
    wiki(app, |store| {
        store.put_content(all).unwrap();
    });
}

fn tells(app: &mut TestApp, event: WikiEvent) {
    says(app, event);
    app.wait(REST * 2);
    settle(app);
}

/// What Confluence was asked, by the key of the macro.
type Seen = Arc<Mutex<Vec<String>>>;
type Answer = Arc<Mutex<Result<String, Asked>>>;

/// Stands for Confluence, which gives this for every macro.
fn confluence(app: &mut TestApp, answer: Result<&str, Asked>) -> (Seen, Answer) {
    let (seen, answer) = (
        Seen::default(),
        Arc::new(Mutex::new(answer.map(String::from))),
    );
    let (asked, gives) = (seen.clone(), answer.clone());
    let convert: Arc<Convert> = Arc::new(move |it, page, doc, copy, now| {
        asked.lock().unwrap().push(it.key.clone());
        let html = gives.lock().unwrap().clone()?;
        copy.with(|store| {
            keep(it, page, doc, &html, store, now)?;
            Ok(kept(it, page, doc, store, now)?.unwrap())
        })
    });
    with(app, |shell, _, _| {
        *shell.wiki.macros.converter.borrow_mut() = Some(convert);
    });
    (seen, answer)
}

/// What the boxes of Confluence say to a screen reader.
fn says_of(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window.find_all("macro-from-confluence").into_iter();
        all.map(|it| it.label().unwrap_or_default().to_string())
            .collect()
    })
}

/// Whether this is a line of the page itself.
fn reads(app: &mut TestApp, words: &str) -> bool {
    let lines = on_page(app, |page, cx| page.reader.read(cx).lines_in_view());
    lines.iter().any(|it| it.0 == words)
}

/// Two of the same macro give two links with one name.
fn click_first(app: &mut TestApp, label: &str) {
    app.window(|window, cx| {
        let at = window.find_all_by_label(label)[0].bounds().center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
}

fn tab_to(app: &mut TestApp, id: impl Into<ElementId>) {
    let id = id.into();
    for _ in 0..60 {
        let is_there = app.window(|window, _| {
            window
                .try_find(id.clone())
                .is_some_and(|it| it.focused() == Some(true))
        });
        if is_there {
            return;
        }
        press(app, "tab");
    }
    panic!("Tab never comes to {id}");
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(
        &mut app,
        &[below(20, "First", PAGE), below(21, "Second", PAGE)],
    );
    // The same macro twice, which is one result in two places.
    show(
        &mut app,
        vec![
            makro("children", &[]),
            line("Between"),
            makro("children", &[]),
        ],
    );
    let count = |app: &mut TestApp| {
        app.window(|window, _| {
            window
                .find_all_by_label("Pages below this one, 2 items")
                .len()
        })
    };
    assert_eq!(count(&mut app), 2);
    assert!(has_label(&mut app, "First"));
    click_first(&mut app, "Second");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(21));
}

#[gpui_kit::test]
fn nothing_jumps(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(&mut app, &[below(20, "First", PAGE)]);
    let blocks = [vec![makro("children", &[])], long(80)].concat();
    show(&mut app, blocks);
    scroll_to(&mut app, 3);
    let place = |app: &mut TestApp| {
        let place = on_page(app, |page, cx| page.place(cx));
        let words = on_page(app, |page, cx| page.reader.read(cx).lines_in_view());
        let at = words
            .into_iter()
            .find(|it| it.0 == "Line 5")
            .unwrap()
            .1
            .origin
            .y;
        (place.item_ix, place.offset_in_item, at)
    };
    let was = place(&mut app);
    // The list above gets longer. It is near enough to be drawn.
    let more: Vec<Content> = (30..50)
        .map(|id| below(id, &format!("Page {id}"), PAGE))
        .collect();
    put(&mut app, &more);
    tells(&mut app, WikiEvent::Tree(7));
    assert_eq!(place(&mut app), was);
    let has_grown = |app: &mut TestApp| has_label(app, "Pages below this one, 21 items");
    scroll_to(&mut app, 0);
    settle(&mut app);
    assert!(has_grown(&mut app));

    // While it is worked out again, it has the room that it had.
    let height =
        |app: &mut TestApp| app.window(|window, _| window.find("macro-room").bounds().size.height);
    let was = height(&mut app);
    let shell = app.shell();
    let now = app.window(|window, cx| {
        let page = shell.read(cx).open_page().unwrap();
        page.update(cx, |page, cx| page.hear(&WikiEvent::Gone(vec![4]), cx));
        window.render_frame(cx);
        assert!(!window.find_all_by_label("Working out a macro").is_empty());
        window.find("macro-room").bounds().size.height
    });
    assert_eq!(now, was);
}

#[gpui_kit::test]
fn a_page_that_is_gone_leaves_the_list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(
        &mut app,
        &[below(20, "Secret", PAGE), below(21, "Open", PAGE)],
    );
    show(&mut app, vec![makro("children", &[])]);
    assert!(has_label(&mut app, "Secret"));
    wiki(&mut app, |store| store.remove(&[20]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![20]));
    settle(&mut app);
    assert!(!has_label(&mut app, "Secret"));
    assert!(has_label(&mut app, "Open"));
}

#[gpui_kit::test]
fn offline(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let old = makro("global-reports", &[]);
    show(&mut app, vec![line("Text")]);
    // One was asked for before.
    let blocks = vec![
        makro("toc", &[]),
        heading("A heading"),
        old,
        makro("network", &[]),
    ];
    wiki(&mut app, |store| {
        store
            .put_text(PAGE, &text("With macros", blocks.clone(), 1))
            .unwrap();
        let doc = store.text(PAGE).unwrap().unwrap().doc;
        let Block::Macro(it) = &adf::read(&doc)[2] else {
            panic!("a macro");
        };
        let hours = Utc::now() - TimeDelta::hours(3);
        keep(
            it,
            PAGE,
            &doc,
            r#"<p><a href="https://example.com/o">Orphans</a></p>"#,
            store,
            hours,
        )
        .unwrap();
    });
    confluence(&mut app, Err(Asked::Offline));
    tells(&mut app, WikiEvent::Changed(vec![PAGE]));
    assert!(has_label(&mut app, "Table of contents, 1 item"));
    assert!(has_label(&mut app, "Orphans"));
    let hours = Utc::now() - TimeDelta::hours(3);
    let old = crate::panel::when(hours, Utc::now());
    let old = format!("The global-reports, From {old}. Can't reach Confluence");
    assert_eq!(
        says_of(&mut app),
        [old.as_str(), "The network, Can't reach Confluence"]
    );
}

#[gpui_kit::test]
fn failed_twice(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let (seen, answer) = confluence(
        &mut app,
        Err(Asked::Refused {
            status: 400,
            messages: vec![],
        }),
    );
    show(&mut app, vec![makro("network", &[])]);
    settle(&mut app);
    // Also when something else on the site changes.
    tells(&mut app, WikiEvent::Changed(vec![4]));
    assert_eq!(seen.lock().unwrap().len(), 1);
    says(&mut app, WikiEvent::Problem(None));
    settle(&mut app);
    assert_eq!(seen.lock().unwrap().len(), 1);
    app.click("macro-again");
    settle(&mut app);
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert!(is_on_screen(&mut app, "macro-again"));

    // Without a connection it goes on by itself once there is one.
    *answer.lock().unwrap() = Err(Asked::Offline);
    app.click("macro-again");
    settle(&mut app);
    *answer.lock().unwrap() = Ok(r#"<p><a href="https://example.com/h">Here it is</a></p>"#.into());
    settle(&mut app);
    assert_eq!(seen.lock().unwrap().len(), 3);
    says(&mut app, WikiEvent::Problem(None));
    settle(&mut app);
    assert_eq!(seen.lock().unwrap().len(), 4);
    assert!(has_label(&mut app, "Here it is"));
    assert!(!is_on_screen(&mut app, "macro-again"));
    // It is new, so nobody asks again.
    tells(&mut app, WikiEvent::Changed(vec![4]));
    assert_eq!(seen.lock().unwrap().len(), 4);
}

#[gpui_kit::test]
fn asks_when_it_comes_near(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let (seen, _) = confluence(&mut app, Ok("<p>Result</p>"));
    let all = (0..200).flat_map(|at| {
        let number = at.to_string();
        [
            makro("network", &[("max", &number)]),
            line("a"),
            line("b"),
            line("c"),
        ]
    });
    show(&mut app, all.collect());
    let first = seen.lock().unwrap().len();
    assert!((1..40).contains(&first), "{first}");
    scroll_to(&mut app, 400);
    settle(&mut app);
    let more = seen.lock().unwrap().len();
    assert!(more > first && more < 80, "{more}");
}

#[gpui_kit::test]
fn what_is_in_a_macro_stays_readable(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let unknown = r#"<img class="wysiwyg-unknown-macro" src="https://example.atlassian.net/x" />"#;
    let (_, answer) = confluence(&mut app, Err(Asked::Offline));
    let body = json!([line("In the macro")]);
    let boxed = with_body(makro("old-app-box", &[]), body.clone());
    let hidden = with_body(
        makro("excerpt", &[("hidden", "true")]),
        json!([line("Hidden")]),
    );
    let excerpt = with_body(
        makro("excerpt", &[]),
        json!([line("Shown again elsewhere")]),
    );
    show(&mut app, vec![boxed, excerpt, hidden]);
    assert!(reads(&mut app, "In the macro"));
    // Text of the page itself, that can be selected and commented on.
    assert!(reads(&mut app, "Shown again elsewhere"));
    assert!(!reads(&mut app, "Hidden"));
    *answer.lock().unwrap() = Ok(unknown.into());
    says(&mut app, WikiEvent::Problem(None));
    settle(&mut app);
    let gone = "The old-app-box, The app that this is from isn't on this site any more.";
    assert!(has_label(&mut app, gone));
    assert!(reads(&mut app, "In the macro"));
}

#[gpui_kit::test]
fn contents_go_to_headings(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let zone = with_body(makro("toc-zone", &[("location", "top")]), {
        let far = [long(60), vec![heading("In the zone")], long(30)].concat();
        json!(far)
    });
    let blocks = [
        vec![makro("toc", &[]), zone],
        long(60),
        vec![heading("Far away")],
        long(40),
    ];
    show(&mut app, blocks.concat());
    // The one of the page leaves out what is in the zone, and the zone has only its own.
    let link = |app: &mut TestApp, name: &'static str| {
        click_first(app, name);
        settle(app);
        settle(app);
    };
    link(&mut app, "In the zone");
    let at_top = |app: &mut TestApp| {
        let lines = on_page(app, |page, cx| page.reader.read(cx).lines_in_view());
        let view = on_page(app, |page, cx| {
            page.reader.read(cx).list().viewport_bounds()
        });
        let first = lines
            .into_iter()
            .find(|it| it.1.top() >= view.top() - px(1.));
        first.unwrap().0
    };
    assert_eq!(at_top(&mut app), "In the zone");
    scroll_to(&mut app, 0);
    link(&mut app, "Far away");
    assert_eq!(top(&mut app), "Far away");
    // They follow the text.
    scroll_to(&mut app, 0);
    wiki(&mut app, |store| {
        let new = Content {
            version: Some(version(2)),
            ..content(PAGE, "With macros")
        };
        store.put_content(&[new]).unwrap();
        let blocks = vec![makro("toc", &[]), heading("One"), heading("Two")];
        store
            .put_text(PAGE, &text("With macros", blocks, 2))
            .unwrap();
    });
    on_page(&mut app, |page, cx| {
        page.go_to_place(Default::default(), cx)
    });
    tells(&mut app, WikiEvent::Changed(vec![PAGE]));
    assert!(has_label(&mut app, "Table of contents, 2 items"));
}

fn selected(app: &mut TestApp) -> Vec<u64> {
    let ids: Vec<u64> = (1..60).collect();
    app.window(|window, _| {
        let is_there = |id: &u64| !window.find_all(("tree-row", *id)).is_empty();
        ids.into_iter().filter(is_there).collect()
    })
}

#[gpui_kit::test]
fn tree(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(
        &mut app,
        &[below(20, "Child", PAGE), below(21, "Grandchild", 20)],
    );
    let params = [
        ("root", "@home"),
        ("searchBox", "true"),
        ("expandCollapseAll", "true"),
    ];
    show(&mut app, vec![makro("pagetree", &params)]);
    // The first level, below the overview.
    assert_eq!(selected(&mut app), [2, 3, PAGE]);
    assert!(has_label(
        &mut app,
        "With macros, page, level 1, 3 of 3, you are here"
    ));
    // Only the keyboard. It starts at this page.
    tab_to(&mut app, "macro-tree");
    press(&mut app, "right");
    assert_eq!(selected(&mut app), [2, 3, PAGE, 20]);
    press(&mut app, "right");
    press(&mut app, "right");
    assert_eq!(selected(&mut app), [2, 3, PAGE, 20, 21]);
    press(&mut app, "left");
    assert_eq!(selected(&mut app), [2, 3, PAGE, 20]);
    press(&mut app, "left");
    press(&mut app, "left");
    assert_eq!(selected(&mut app), [2, 3, PAGE]);
    app.click("expand-all");
    settle(&mut app);
    assert_eq!(selected(&mut app), [2, 3, 4, PAGE, 20, 21]);
    app.click("collapse-all");
    settle(&mut app);
    assert_eq!(selected(&mut app), [2, 3, PAGE]);
    tab_to(&mut app, "macro-tree");
    press(&mut app, "home");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(2));
}

#[gpui_kit::test]
fn search_box(cx: &mut TestAppContext) {
    let mut app = open(cx);
    show(
        &mut app,
        vec![makro("livesearch", &[]), line("Below the box")],
    );
    let words = |app: &mut TestApp| {
        let lines = on_page(app, |page, cx| page.reader.read(cx).lines_in_view());
        lines
            .into_iter()
            .find(|it| it.0 == "Below the box")
            .unwrap()
            .1
    };
    let was = words(&mut app);
    app.click("macro-search");
    type_text(&mut app, "lo");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "macro-results"));
    assert!(has_label(&mut app, "Long page, page"));
    assert_eq!(words(&mut app), was);
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "macro-results"));
    press(&mut app, "down");
    assert!(is_on_screen(&mut app, "macro-results"));
    // Enter before the answer is about the new words, not about what shows.
    press(&mut app, "backspace");
    press(&mut app, "backspace");
    type_text(&mut app, "with macros");
    press(&mut app, "enter");
    assert_eq!(main(&mut app), Some(PAGE));
    press(&mut app, "backspace");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "macro-results"));
    // Something is gone: what shows can name it.
    says(&mut app, WikiEvent::Gone(vec![4]));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "macro-results"));
    // Escape also stops an answer that is on its way.
    for _ in 0..12 {
        press(&mut app, "backspace");
    }
    type_text(&mut app, "lo");
    press(&mut app, "escape");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "macro-results"));
    press(&mut app, "backspace");
    type_text(&mut app, "o");
    press(&mut app, "enter");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    assert_eq!(main(&mut app), Some(2));
}

/// The keyboard brings a result into view.
#[gpui_kit::test]
fn many_results(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let more: Vec<Content> = (30..45)
        .map(|id| content(id, &format!("Zebra {id}")))
        .collect();
    put(&mut app, &more);
    show(&mut app, vec![makro("livesearch", &[])]);
    app.click("macro-search");
    type_text(&mut app, "zebra");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    let is_last_in_view = |app: &mut TestApp| {
        app.window(|window, _| {
            let list = window.find("macro-results").bounds();
            let last = window.find_all(("macro-result", 14_usize)).pop();
            last.is_some_and(|it| it.bounds().bottom() <= list.bottom())
        })
    };
    assert!(!is_last_in_view(&mut app));
    for _ in 0..14 {
        press(&mut app, "down");
    }
    settle(&mut app);
    assert!(is_last_in_view(&mut app));
}

#[gpui_kit::test]
fn report(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1100., 1500.);
    let labelled = |id: u64| {
        let extras = Extras {
            labels: vec!["vat".into()],
            likes: id,
            ..Extras::default()
        };
        Content {
            extras: Some(extras),
            ..content(id, &format!("Report {id}"))
        }
    };
    let all: Vec<Content> = (100..145).map(labelled).collect();
    let mut rest: Vec<Content> = [1, 2, 3, 4].map(|id| content(id, "Other")).into();
    rest[0].parent = None;
    rest.iter_mut()
        .for_each(|it| it.extras = Some(Extras::default()));
    wiki(&mut app, |store| {
        store.put_content(&rest).unwrap();
        store.put_content(&all).unwrap();
    });
    let params = [
        ("labels", "vat"),
        ("maxResults", "50"),
        ("showLikesCount", "true"),
    ];
    show(&mut app, vec![makro("content-report-table", &params)]);
    // The labels of the page itself count too.
    let own = Content {
        extras: Some(Extras::default()),
        ..content(PAGE, "With macros")
    };
    put(&mut app, &[own]);
    tells(&mut app, WikiEvent::ExtrasComplete);
    let rows = |app: &mut TestApp| -> Vec<usize> {
        app.window(|window, _| {
            let is_there = |at: &usize| !window.find_all(("report-row", *at)).is_empty();
            (0..60).filter(is_there).collect()
        })
    };
    assert_eq!(rows(&mut app).len(), 20);
    assert!(has_label(&mut app, "Content with the label vat, 45 items"));
    // The heading and the button in it.
    assert!(has_label(&mut app, "Likes") && has_label(&mut app, "Sort by Likes"));
    // By likes, and then the other way around.
    click_id(&mut app, ("sort", 3_usize));
    assert!(has_label(&mut app, "Report 100"));
    click_id(&mut app, ("sort", 3_usize));
    assert!(has_label(&mut app, "Report 144"));
    assert!(!has_label(&mut app, "Report 100"));
    app.click("report-next");
    app.click("report-next");
    settle(&mut app);
    assert!(has_label(&mut app, "Report 100"));
    assert_eq!(rows(&mut app).len(), 5);
}

#[gpui_kit::test]
fn more_of_a_report(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let all: Vec<Content> = (100..130)
        .map(|id| Content {
            extras: Some(Extras {
                labels: vec!["vat".into()],
                ..Extras::default()
            }),
            ..content(id, &format!("Report {id}"))
        })
        .collect();
    let mut rest: Vec<Content> = [1, 2, 3, 4].map(|id| content(id, "Other")).into();
    rest[0].parent = None;
    rest.push(content(PAGE, "With macros"));
    rest.iter_mut()
        .for_each(|it| it.extras = Some(Extras::default()));
    put(&mut app, &all);
    let params = [("labels", "vat,tax"), ("maxResults", "5")];
    show(&mut app, vec![makro("content-report-table", &params)]);
    put(&mut app, &rest);
    tells(&mut app, WikiEvent::ExtrasComplete);
    app.click("report-more");
    app.wait(Duration::from_secs(2));
    settle(&mut app);
    // All of them, with the filters that find them.
    let count = app.window(|window, _| window.find("result-count").label().unwrap().to_string());
    assert!(count.starts_with("30 results"), "{count}");
    assert!(is_on_screen(&mut app, "clear-filters"));
}

#[gpui_kit::test]
fn updates_get_longer(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let all: Vec<Content> = (100..140)
        .map(|id| content(id, &format!("Page {id}")))
        .collect();
    put(&mut app, &all);
    let params = [("spaces", "@all"), ("types", "page")];
    show(&mut app, vec![makro("recently-updated", &params)]);
    let count = |app: &mut TestApp| -> usize {
        app.window(|window, _| {
            (0..100_usize)
                .filter(|at| !window.find_all(("row", *at)).is_empty())
                .count()
        })
    };
    let first = count(&mut app);
    assert_eq!(first, 15);
    app.click("list-more");
    settle(&mut app);
    assert_eq!(count(&mut app), 30);
}

#[gpui_kit::test]
fn dashboard_of_starred_spaces(cx: &mut TestAppContext) {
    let mut app = open(cx);
    show(
        &mut app,
        vec![makro("recently-updated-dashboard", &[("types", "page")])],
    );
    assert!(has_label(&mut app, "Long page"));
    app.click("Starred spaces");
    settle(&mut app);
    assert!(!has_label(&mut app, "Long page"));
    app.click("All updates");
    settle(&mut app);
    assert!(has_label(&mut app, "Long page"));
}

#[gpui_kit::test]
fn in_a_line(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let (_, _) = confluence(&mut app, Ok("<p>42 days</p>"));
    let mut cheese = makro("cheese", &[]);
    let mut countdown = makro("countdown", &[]);
    let mut anchor = makro("anchor", &[("", "here")]);
    for it in [&mut cheese, &mut countdown, &mut anchor] {
        it["type"] = "inlineExtension".into();
    }
    let text = |words: &str| json!({"type": "text", "text": words});
    let content = json!([
        text("Say "),
        cheese,
        text(" in "),
        countdown,
        text("."),
        anchor
    ]);
    show(
        &mut app,
        vec![json!({"type": "paragraph", "content": content})],
    );
    let lines = on_page(&mut app, |page, cx| page.reader.read(cx).lines_in_view());
    let lines: Vec<String> = lines.into_iter().map(|it| it.0).collect();
    assert!(
        lines.contains(&"Say I like cheese! in 42 days.".to_string()),
        "{lines:?}"
    );
}

/// Confluence saves these in a line, with nothing next to them.
#[gpui_kit::test]
fn alone_in_a_line(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let alone = |key: &str| {
        let mut one = makro(key, &[]);
        one["type"] = "inlineExtension".into();
        let space = json!({"type": "text", "text": " "});
        json!({"type": "paragraph", "content": [one, space]})
    };
    let blocks = vec![alone("livesearch"), alone("pagetree"), line("Text below")];
    show(&mut app, blocks);
    assert!(is_on_screen(&mut app, "macro-search"));
    assert!(is_on_screen(&mut app, "macro-tree"));
    assert!(reads(&mut app, "Text below"));
}

/// With the mouse, which presses outside the box.
#[gpui_kit::test]
fn press_a_result(cx: &mut TestAppContext) {
    let mut app = open(cx);
    show(&mut app, vec![makro("livesearch", &[])]);
    app.click("macro-search");
    type_text(&mut app, "lo");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    let at = app.window(|window, cx| {
        let row = window.find(("macro-result", 0_usize)).bounds();
        window.pointer_down(row.center(), MouseButton::Left, cx);
        row.center()
    });
    settle(&mut app);
    app.window(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    settle(&mut app);
    assert_eq!(main(&mut app), Some(2));
}

/// The box is at the bottom of a low window.
#[gpui_kit::test]
fn results_stay_in_the_window(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 720., 640.);
    let more: Vec<Content> = (30..45)
        .map(|id| content(id, &format!("Zebra {id}")))
        .collect();
    put(&mut app, &more);
    show(
        &mut app,
        [long(60), vec![makro("livesearch", &[])]].concat(),
    );
    scroll_to(&mut app, 60);
    settle(&mut app);
    app.click("macro-search");
    type_text(&mut app, "zebra");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    for _ in 0..14 {
        press(&mut app, "down");
    }
    settle(&mut app);
    app.window(|window, _| {
        let list = window.find("macro-results").bounds();
        let row = window.find(("macro-result", 14_usize)).bounds();
        assert!(
            list.top() >= px(0.) && list.bottom() <= px(640.),
            "{list:?}"
        );
        assert!(
            row.top() >= list.top() && row.bottom() <= list.bottom(),
            "{row:?}"
        );
    });
}

/// Two boxes of the old editor with a macro in each don't share what someone does in it.
#[gpui_kit::test]
fn macros_in_macros(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1100., 2000.);
    let all: Vec<Content> = (100..140)
        .map(|id| content(id, &format!("Page {id}")))
        .collect();
    put(&mut app, &all);
    let panel = |inside: Value| with_body(makro("panel", &[]), json!([inside]));
    let updates = makro("recently-updated", &[("types", "page")]);
    let deep = panel(with_body(
        makro("info", &[]),
        json!([makro("children", &[])]),
    ));
    show(
        &mut app,
        vec![panel(makro("livesearch", &[])), panel(updates), deep],
    );
    app.click("list-more");
    settle(&mut app);
    app.click("macro-search");
    type_text(&mut app, "lo");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "macro-results"));
    assert!(has_label(&mut app, "Long page, page"));
    assert!(is_on_screen(&mut app, ("row", 29_usize)));
    assert!(has_label(&mut app, "Pages below this one, empty"));
}

#[gpui_kit::test]
fn nothing_stays_of_a_closed_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    show(&mut app, vec![line("Text")]);
    wiki(&mut app, |store| {
        let blocks = vec![makro("children", &[])];
        store.put_text(4, &text("Below it", blocks, 2)).unwrap();
    });
    with(&mut app, |shell, window, cx| {
        shell.open_content(4, None, How::Here, Where::Side, window, cx);
    });
    let works = with(&mut app, |shell, _, cx| {
        let page = shell.side_page().unwrap();
        let macros = page.read(cx).macros.clone();
        assert_eq!(macros.seats.borrow().len(), 1);
        macros.works.downgrade()
    });
    app.click("close-side");
    settle(&mut app);
    assert!(works.upgrade().is_none());
}

/// The page was out of view when the connection came back, and when its list changed.
#[gpui_kit::test]
fn out_of_view(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let (_, answer) = confluence(&mut app, Err(Asked::Offline));
    put(&mut app, &[below(20, "First", PAGE)]);
    show(
        &mut app,
        vec![makro("network", &[]), makro("children", &[])],
    );
    assert_eq!(says_of(&mut app), ["The network, Can't reach Confluence"]);
    go(&mut app, 2);
    settle(&mut app);
    *answer.lock().unwrap() = Ok("<p>There</p>".into());
    says(&mut app, WikiEvent::Problem(None));
    put(&mut app, &[below(21, "Second", PAGE)]);
    tells(&mut app, WikiEvent::Tree(7));
    press(&mut app, "alt-left");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(PAGE));
    assert_eq!(says_of(&mut app), ["The network"]);
    assert!(has_label(&mut app, "Pages below this one, 2 items"));
}

/// The button that had the keyboard is gone.
#[gpui_kit::test]
fn keyboard_goes_on(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1100., 2000.);
    let (_, answer) = confluence(&mut app, Err(Asked::Offline));
    let all: Vec<Content> = (100..125)
        .map(|id| content(id, &format!("Page {id}")))
        .collect();
    put(&mut app, &all);
    let updates = makro("recently-updated", &[("types", "page")]);
    show(&mut app, vec![makro("network", &[]), updates]);
    let is_focused = |app: &mut TestApp, id: gpui_kit::ElementId| {
        app.window(|window, _| window.find(id).focused() == Some(true))
    };
    tab_to(&mut app, "macro-again");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(is_focused(&mut app, "macro-again".into()));
    *answer.lock().unwrap() = Ok("<p>There</p>".into());
    press(&mut app, "enter");
    settle(&mut app);
    assert!(is_focused(&mut app, "macro-in-browser".into()));
    tab_to(&mut app, "list-more");
    press(&mut app, "enter");
    settle(&mut app);
    let shell = app.shell();
    let first_new = app.window(|window, cx| {
        let page = shell.read(cx).open_page().unwrap();
        let macros = page.read(cx).macros.clone();
        let seats = macros.seats.borrow();
        let mut all = seats
            .values()
            .filter_map(|it| it.read(cx).list.first_new.clone());
        all.find(|it| it.1.is_focused(window)).map(|it| it.0)
    });
    assert_eq!(first_new, Some(15));
}

/// An excerpt in a tree belongs to its own row, not to the one with the cursor.
#[gpui_kit::test]
fn menu_in_a_tree(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let about = |words: &str| with_body(makro("excerpt", &[]), json!([line(words)]));
    put(
        &mut app,
        &[below(20, "First", PAGE), below(21, "Second", PAGE)],
    );
    wiki(&mut app, |store| {
        for (id, title) in [(20, "First"), (21, "Second")] {
            let words = format!("About {title}");
            store
                .put_text(id, &text(title, vec![about(&words)], 1))
                .unwrap();
        }
    });
    let params = [("root", "@self"), ("excerpt", "true")];
    show(&mut app, vec![makro("pagetree", &params)]);
    // Below the second row.
    app.window(|window, cx| {
        let row = window.find(("tree-row", 21_u64)).bounds();
        let at = gpui_kit::point(row.left() + px(60.), row.bottom() + px(10.));
        window.pointer_down(at, MouseButton::Right, cx);
        window.pointer_up(at, MouseButton::Right, cx);
    });
    settle(&mut app);
    crate::board::tests::click_in_menu(&mut app, "Open");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(21));

    // With the keyboard it is the row of the cursor.
    go(&mut app, PAGE);
    settle(&mut app);
    tab_to(&mut app, "macro-tree");
    press(&mut app, "home");
    press(&mut app, "shift-f10");
    settle(&mut app);
    crate::board::tests::click_in_menu(&mut app, "Open");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(20));
}

/// More boxes than the window has room for, and more than show at first.
#[gpui_kit::test]
fn map_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let all = (100..220).map(|id| Content {
        extras: Some(Extras {
            labels: vec!["vat".into()],
            ..Extras::default()
        }),
        ..content(id, &format!("Page {id}"))
    });
    put(&mut app, &all.collect::<Vec<_>>());
    show(&mut app, vec![makro("navmap", &[("", "vat")])]);
    let own = Content {
        extras: Some(Extras::default()),
        ..content(PAGE, "With macros")
    };
    let rest = [1, 2, 3, 4].map(|id| Content {
        parent: (id > 1).then_some(1),
        ..Content { id, ..own.clone() }
    });
    put(&mut app, &rest);
    put(&mut app, &[own]);
    tells(&mut app, WikiEvent::ExtrasComplete);
    for _ in 0..200 {
        if is_on_screen(&mut app, "list-longer")
            && app.window(|window, _| window.find("list-longer").focused() == Some(true))
        {
            break;
        }
        press(&mut app, "tab");
    }
    settle(&mut app);
    let view = on_page(&mut app, |page, cx| {
        page.reader.read(cx).list().viewport_bounds()
    });
    let last = app.window(|window, _| window.find(("box", 99_usize)).bounds());
    assert!(last.bottom() <= view.bottom(), "{last:?} {view:?}");
    press(&mut app, "enter");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(200));
}

#[gpui_kit::test]
fn results_go_along(cx: &mut TestAppContext) {
    let mut app = open(cx);
    show(
        &mut app,
        [long(3), vec![makro("livesearch", &[])], long(80)].concat(),
    );
    app.click("macro-search");
    type_text(&mut app, "lo");
    app.wait(Duration::from_millis(200));
    settle(&mut app);
    let gap = |app: &mut TestApp| {
        app.window(|window, _| {
            window.find("macro-results").bounds().top()
                - window.find("macro-search").bounds().bottom()
        })
    };
    let was = gap(&mut app);
    let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-40.)));
    app.window(|window, cx| window.scroll("content-9", delta, cx));
    app.settle();
    assert_eq!(gap(&mut app), was);
}

/// Jirst works it out itself, so Confluence isn't asked.
#[gpui_kit::test]
fn copy_that_was_unreadable(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let (seen, _) = confluence(&mut app, Ok("<p>No</p>"));
    put(&mut app, &[below(20, "First", PAGE)]);
    show(&mut app, vec![makro("children", &[])]);
    on_page(&mut app, |page, cx| {
        page.macros.works.update(cx, |works, cx| {
            works.all[0].ready = Some(Rc::new(Ready::Problem(UNREAD.into())));
            cx.notify();
        });
    });
    tab_to(&mut app, "macro-again");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(has_label(&mut app, "First"));
    assert!(!is_on_screen(&mut app, "macro-again"));
    assert!(seen.lock().unwrap().is_empty());
    // Tab goes on to the link in the list.
    press(&mut app, "tab");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(20));
}

/// Someone changes the macro: what was chosen in the old one is gone.
#[gpui_kit::test]
fn another_macro_in_its_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(
        &mut app,
        &[below(20, "Child", PAGE), below(21, "Grandchild", 20)],
    );
    let all = ("expandCollapseAll", "true");
    show(&mut app, vec![makro("pagetree", &[("root", "@self"), all])]);
    app.click("expand-all");
    settle(&mut app);
    assert!(is_on_screen(&mut app, ("tree-row", 21_u64)));
    wiki(&mut app, |store| {
        let new = Content {
            version: Some(version(2)),
            ..content(PAGE, "With macros")
        };
        store.put_content(&[new]).unwrap();
        let blocks = vec![makro("pagetree", &[("root", "@self"), ("startDepth", "1")])];
        store
            .put_text(PAGE, &text("With macros", blocks, 2))
            .unwrap();
    });
    tells(&mut app, WikiEvent::Changed(vec![PAGE]));
    assert!(!is_on_screen(&mut app, "expand-all"));
    assert!(is_on_screen(&mut app, ("tree-row", 20_u64)));
    assert!(!is_on_screen(&mut app, ("tree-row", 21_u64)));
}

/// Every kind of list and box at once, in both widths: nothing panics and all of it is there.
#[gpui_kit::test]
fn every_macro_draws(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1100., 3000.);
    confluence(
        &mut app,
        Ok("<h2>From Confluence</h2><table><tr><td>A</td></tr></table>"),
    );
    let blog = Content {
        kind: jirst_core::wiki::Kind::Blog,
        parent: None,
        made: Some(at(3)),
        extras: Some(Extras {
            labels: vec!["vat".into()],
            ..Extras::default()
        }),
        ..content(60, "Écrit in December")
    };
    put(
        &mut app,
        &[blog, below(20, "Child", PAGE), below(21, "Grandchild", 20)],
    );
    wiki(&mut app, |store| {
        store
            .put_text(60, &text("Post", vec![line("Text of the post")], 1))
            .unwrap();
        let comment = Comment {
            id: 200,
            page: 2,
            parent: None,
            by: Some("kim".into()),
            at: at(9),
            version: version(1),
            doc: json!({"type": "doc", "version": 1, "content": []}),
            likes: None,
            liked: None,
            about: None,
        };
        store.put_comments(&[comment]).unwrap();
    });
    let some: [(&str, &[(&str, &str)]); 15] = [
        (
            "children",
            &[
                ("all", "true"),
                ("style", "h3"),
                ("excerptType", "rich content"),
            ],
        ),
        ("blog-posts", &[]),
        ("blog-posts", &[("content", "titles")]),
        ("recently-updated", &[("theme", "social")]),
        ("recently-updated", &[("theme", "sidebar")]),
        ("content-by-user", &[("author", "kim")]),
        ("favpages", &[]),
        ("index", &[]),
        ("navmap", &[("", "vat"), ("title", "Map")]),
        ("search", &[("query", "long")]),
        ("pagetreesearch", &[]),
        ("status", &[("title", "Done"), ("colour", "Green")]),
        ("loremipsum", &[("", "1")]),
        ("contentbylabel", &[]),
        ("legacy-content", &[]),
    ];
    for (key, params) in some {
        show(&mut app, vec![heading("Before"), makro(key, params)]);
        // Another page in between, so that it is made again.
        assert!(!has_label(&mut app, "Working out a macro"), "{key}");
        assert!(has_label(&mut app, "Before"), "{key}");
        go(&mut app, 4);
        wiki(&mut app, |store| store.remove(&[PAGE]).unwrap());
        says(&mut app, WikiEvent::Gone(vec![PAGE]));
    }
}

/// A table with the mark that a chart finds it by.
fn sales() -> Value {
    let cell = |kind: &str, words: &str| json!({"type": kind, "content": [line(words)]});
    let row = |kind: &str, words: [&str; 3]| {
        let cells = words.map(|it| cell(kind, it));
        json!({"type": "tableRow", "content": cells})
    };
    json!({"type": "table", "content": [
        row("tableHeader", ["Region", "Sales", "Costs"]),
        row("tableCell", ["North", "1.200", "7,5"]),
        row("tableCell", ["South", "900", "soon"]),
        row("tableCell", ["West", "300", "4"]),
    ], "marks": [{"type": "fragment", "attrs": {"localId": "data"}}]})
}

/// The same with numbers across.
fn years() -> Value {
    let mut table = sales();
    for (row, year) in [(1, "2024"), (2, "2025"), (3, "2026")] {
        table["content"][row]["content"][0]["content"][0] = line(year);
    }
    table
}

fn chart_of(kind: &str, style: Value, legend: Value) -> Value {
    json!({"type": "extension",
        "attrs": {"extensionType": "com.atlassian.chart", "extensionKey": "chart:default",
            "parameters": {"chartType": kind, "extensionTitle": "Chart",
                "dataConsumerFallback": ["data"],
                "chartGroup": {"dataTab": {"xAxisIdxField": "0", "yAxisIdxField": ["1", "2"]},
                    "customizeTab": {"styleField": style, "legendField": legend,
                        "titlesField": {"chartTitle": "Per region"}}}}},
        "marks": [{"type": "dataConsumer", "attrs": {"sources": ["data"]}}]})
}

/// Before that, a count would be too low.
fn jira_is_copied(app: &mut TestApp) {
    store(app, |store| {
        store.set_setting("sync.first_copy_done", "true").unwrap();
    });
}

fn list_card(jql: &str) -> Value {
    json!({"type": "blockCard", "attrs": {
        "url": format!("https://example.atlassian.net/issues/?jql={jql}"),
        "datasource": {"id": "d8b75300-dfda-4519-b6cd-e49abbd50401",
            "parameters": {"cloudId": "x", "jql": jql},
            "views": [{"type": "table",
                "properties": {"columns": [{"key": "status"}, {"key": "unknown"}]}}]}}})
}

#[gpui_kit::test]
fn a_chart_as_table(cx: &mut TestAppContext) {
    let mut app = open(cx);
    show(
        &mut app,
        vec![sales(), chart_of("BAR", json!({}), json!({}))],
    );
    assert!(has_label(&mut app, "Bar chart, Per region"));
    assert!(has_label(
        &mut app,
        "1 cell isn't a number, so it isn't in the chart."
    ));
    app.click("flip-chart");
    settle(&mut app);
    assert!(has_label(&mut app, "Bar chart, Per region, 3 items"));
    assert!(has_label(&mut app, "Show as chart: Bar chart, Per region"));
    app.click("flip-chart");
    settle(&mut app);
    assert!(!has_label(&mut app, "Bar chart, Per region, 3 items"));
}

/// The button that has the focus, also when the chart is higher than the window.
#[gpui_kit::test]
fn a_high_chart_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1100., 640.);
    let mut blocks: Vec<_> = (0..8).map(|_| line("Before")).collect();
    let high = json!({"height": 900});
    blocks.extend([sales(), chart_of("BAR", high, json!({}))]);
    show(&mut app, blocks);
    app.click("page-in-browser");
    tab_to(&mut app, "flip-chart");
    settle(&mut app);
    let at = app.window(|window, _| window.find("flip-chart").bounds());
    assert!(at.top() > px(60.) && at.bottom() < px(640.), "{at:?}");
}

/// All numbers next to bars that lie down are on one line.
#[gpui_kit::test]
fn large_numbers_next_to_bars(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1100., 3000.);
    let mut table = sales();
    let amount = &mut table["content"][1]["content"][1]["content"][0];
    *amount = line("€ 12.345.678");
    let lying = json!({"orientation": "horizontal"});
    show(&mut app, vec![table, chart_of("BAR", lying, json!({}))]);
    let sizes = app.window(|window, _| {
        let all = (0_usize..2).flat_map(|it| window.find_all(("lying-number", it)));
        all.map(|it| it.bounds().size).collect::<Vec<_>>()
    });
    assert!(sizes.len() > 3);
    assert!(sizes.iter().all(|it| *it == sizes[0]), "{sizes:?}");
}

/// The bar for more columns is in view, not below the last row.
#[gpui_kit::test]
fn a_wide_list_shows_that_it_scrolls(cx: &mut TestAppContext) {
    let mut app = open(cx);
    jira_is_copied(&mut app);
    resize(&mut app, 560., 330.);
    let mut card = list_card("order by Rank");
    let columns = ["status", "assignee", "fixVersion", "created", "updated"];
    card["attrs"]["datasource"]["views"][0]["properties"]["columns"] =
        columns.iter().map(|it| json!({"key": it})).collect();
    show(&mut app, vec![card]);
    let (bar, list) = app.window(|window, _| {
        let bar = window.find("across-place").bounds();
        (bar, window.find("work-list").bounds())
    });
    assert!(list.bottom() > px(330.), "{list:?}");
    assert!(bar.bottom() <= px(330.), "{bar:?}");
}

/// Next to the page there is no room for all work, so the page stays.
#[gpui_kit::test]
fn a_search_behind_the_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    show(&mut app, vec![line("Words")]);
    let page = main(&mut app);
    let url = "https://example.atlassian.net/issues/?jql=project%20%3D%20AB";
    for how in [How::Behind, How::Side] {
        follow(&mut app, url, how);
        assert_eq!(main(&mut app), page);
        assert_eq!(app.cx.opened_url().as_deref(), Some(url));
    }
    // Without a query it is a filter, which the browser has.
    let filter = "https://example.atlassian.net/issues/?filter=1&jql=";
    follow(&mut app, filter, How::Here);
    assert_eq!(main(&mut app), page);
    assert_eq!(app.cx.opened_url().as_deref(), Some(filter));
    // Its menu has no place at the side either.
    with(&mut app, |shell, window, cx| {
        let link = Link::new(url.into(), false);
        shell.link_beside(
            link,
            crate::panel::rich_text::Beside::Menu(gpui_kit::point(px(300.), px(300.))),
            window,
            cx,
        );
    });
    settle(&mut app);
    assert!(has_label(&mut app, "Open") && has_label(&mut app, "Open in browser"));
    assert!(!has_label(&mut app, "Open in side panel"));
    assert!(!has_label(&mut app, "Open behind side panel"));
    crate::board::tests::click_in_menu(&mut app, "Open");
    settle(&mut app);
    assert_eq!(main(&mut app), None);
    assert_eq!(all_work_jql(&mut app), "project = AB");
}

#[gpui_kit::test]
fn every_chart_draws(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1100., 3000.);
    let old = |params: &[(&str, &str)]| with_body(makro("chart", params), json!([sales()]));
    let vertical = ("dataOrientation", "vertical");
    let smooth = json!({"showPoints": true, "smooth": true});
    // Numbers across too.
    let scatter = makro("chart", &[("type", "scatter"), vertical]);
    let scatter = with_body(scatter, json!([years()]));
    for chart in [
        chart_of("BAR", json!({}), json!({"legendPosition": "left"})),
        chart_of("BAR", json!({"orientation": "horizontal"}), json!({})),
        chart_of("LINE", smooth, json!({"legendPosition": "right"})),
        chart_of("LINE", json!({}), json!({"legendPosition": "bottom"})),
        chart_of("PIE", json!({}), json!({"showLegend": false})),
        old(&[("type", "bar"), ("stacked", "true"), vertical]),
        old(&[("type", "area"), ("stacked", "true"), vertical]),
        old(&[("type", "area"), ("dataDisplay", "after")]),
        scatter,
        old(&[]),
    ] {
        show(&mut app, vec![heading("Before"), sales(), chart]);
        assert!(is_on_screen(&mut app, "chart-tile"));
        assert!(!has_label(&mut app, "This chart has no numbers."));
        app.click("flip-chart");
        settle(&mut app);
        let flip = flip_says(&mut app);
        assert!(flip.starts_with("Show as chart: "), "{flip}");
        let table = flip.replace("Show as chart: ", "") + ", ";
        let has_table = app.window(|window, _| {
            let all = window.find_all("report");
            all.iter()
                .any(|it| it.label().is_some_and(|it| it.starts_with(&table)))
        });
        assert!(has_table, "{table}");
        go(&mut app, 4);
        wiki(&mut app, |store| store.remove(&[PAGE]).unwrap());
        says(&mut app, WikiEvent::Gone(vec![PAGE]));
    }
}

#[gpui_kit::test]
fn work_items_in_a_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    jira_is_copied(&mut app);
    resize(&mut app, 1100., 3000.);
    let (seen, _) = confluence(&mut app, Err(Asked::Offline));
    let count = [("jqlQuery", "order by Rank"), ("count", "true")];
    let core = |key: &str, params: &[(&str, &str)]| {
        let mut it = makro(key, params);
        it["type"] = "inlineExtension".into();
        json!({"type": "paragraph", "content": [{"type": "text", "text": "See "}, it]})
    };
    show(
        &mut app,
        vec![
            list_card("order by Rank"),
            makro(
                "jira",
                &[
                    ("jqlQuery", "order by Rank"),
                    ("columns", "status"),
                    ("maximumIssues", "2"),
                ],
            ),
            makro("jirachart", &[("jql", "order by Rank")]),
            core("jira", &count),
            makro(
                "gadget",
                &[("url", "x/com.atlassian.streams:activitystream-gadget/a.xml")],
            ),
        ],
    );
    let lists = app.window(|window, _| window.find_all("work-list").len());
    assert_eq!(lists, 2);
    assert!(has_label(&mut app, "1–2"));
    assert!(is_on_screen(&mut app, "chart-tile"));
    assert!(is_on_screen(&mut app, "old-gadget"));
    assert!(has_label(&mut app, "5 work items"));
    assert!(flip_says(&mut app).starts_with("Show as table: "));
    app.click("flip-chart");
    settle(&mut app);
    assert!(flip_says(&mut app).starts_with("Show as chart: "));
    assert!(seen.lock().unwrap().is_empty());
    // The number opens what it counts.
    click_first(&mut app, "5 work items");
    settle(&mut app);
    assert_eq!(main(&mut app), None);
    assert_eq!(all_work_jql(&mut app), "ORDER BY Rank");
}

fn flip_says(app: &mut TestApp) -> String {
    let label = app.window(|window, _| window.find("flip-chart").label().map(String::from));
    label.unwrap()
}

fn all_work_jql(app: &mut TestApp) -> String {
    with(app, |shell, _, cx| {
        let all_work = shell.screens.all_work().unwrap();
        all_work.read(cx).jql().to_string()
    })
}

/// Nobody waits for work items that can't be read.
#[gpui_kit::test]
fn jira_that_is_unreadable(cx: &mut TestAppContext) {
    let mut app = open(cx);
    jira_is_copied(&mut app);
    let (seen, _) = confluence(
        &mut app,
        Ok(r#"<p><a href="https://example.com/a">From Confluence</a></p>"#),
    );
    with(&mut app, |shell, _, cx| {
        shell.board_area.update(cx, |area, cx| area.lose_index(cx));
    });
    let jira = makro("jira", &[("jqlQuery", "order by Rank")]);
    show(&mut app, vec![jira, list_card("order by Rank")]);
    assert!(has_label(&mut app, "From Confluence"));
    assert!(has_label(&mut app, UNREAD_JIRA));
    assert!(is_on_screen(&mut app, "macro-again"));
    assert_eq!(*seen.lock().unwrap(), ["jira"]);
}

/// A read that fails says nothing about the work items, so what is there stays.
#[gpui_kit::test]
fn one_failed_read_of_jira(cx: &mut TestAppContext) {
    let mut app = open(cx);
    jira_is_copied(&mut app);
    let (seen, _) = confluence(
        &mut app,
        Ok(r#"<p><a href="https://example.com/a">From Confluence</a></p>"#),
    );
    let jira = makro(
        "jira",
        &[("jqlQuery", "order by Rank"), ("columns", "status")],
    );
    show(&mut app, vec![jira, list_card("order by Rank")]);
    let lists = |app: &mut TestApp| app.window(|window, _| window.find_all("work-list").len());
    assert_eq!(lists(&mut app), 2);
    let again = |app: &mut TestApp, forget: bool| {
        on_page(app, |page, cx| {
            page.macros.works.update(cx, |works, cx| {
                // A folder can't be opened as a copy.
                works.work.path = std::env::temp_dir();
                for one in &mut works.all {
                    (one.is_stale, one.is_near) = (true, false);
                    one.ready.take_if(|_| forget);
                }
                cx.notify();
            });
        });
        settle(app);
        let is_done = |page: &mut PageView, cx: &mut Context<PageView>| {
            page.macros.works.read(cx).all.iter().all(|it| !it.is_stale)
        };
        assert!(on_page(app, is_done));
    };
    again(&mut app, false);
    assert_eq!(lists(&mut app), 2);
    assert!(seen.lock().unwrap().is_empty());
    // With nothing there yet, Confluence can answer one of them.
    again(&mut app, true);
    assert!(has_label(&mut app, "From Confluence"));
    assert!(has_label(&mut app, UNREAD_JIRA));
}

/// The legend is where the writer put it, also of a chart that doesn't draw its own.
#[gpui_kit::test]
fn legend_beside_a_chart(cx: &mut TestAppContext) {
    let lying = |side: &str| {
        let legend = match side {
            "none" => json!({"showLegend": false}),
            side => json!({"legendPosition": side}),
        };
        chart_of("BAR", json!({"orientation": "horizontal"}), legend)
    };
    for side in ["left", "right", "none"] {
        let mut app = open(cx);
        resize(&mut app, 1100., 3000.);
        show(&mut app, vec![sales(), lying(side)]);
        let (bars, key) = app.window(|window, _| {
            let key = window.try_find(("key", 0_usize)).map(|it| it.bounds());
            (window.find("lying-bars").bounds(), key)
        });
        match (side, key) {
            ("left", Some(key)) => assert!(key.right() <= bars.left(), "{key:?} {bars:?}"),
            ("right", Some(key)) => assert!(key.left() >= bars.right(), "{key:?} {bars:?}"),
            (side, key) => assert!(side == "none" && key.is_none(), "{side} {key:?}"),
        }
    }
    // The old macro, with a scatter chart of two series.
    for (legend, shows) in [("true", true), ("false", false)] {
        let mut app = open(cx);
        resize(&mut app, 1100., 3000.);
        let params = [
            ("type", "scatter"),
            ("dataOrientation", "vertical"),
            ("legend", legend),
        ];
        let chart = with_body(makro("chart", &params), json!([years()]));
        show(&mut app, vec![chart]);
        assert_eq!(is_on_screen(&mut app, ("key", 1_usize)), shows, "{legend}");
    }
}

/// An old result can name work items that this person may not see any more.
#[gpui_kit::test]
fn an_old_result_about_jira(cx: &mut TestAppContext) {
    for (hours, shows) in [(2, false), (0, true)] {
        let mut app = open(cx);
        let jira = makro("jira", &[("jqlQuery", "assignee in membersOf(\"admins\")")]);
        show(&mut app, vec![line("Text")]);
        confluence(&mut app, Err(Asked::Offline));
        wiki(&mut app, |store| {
            let blocks = vec![jira.clone()];
            store
                .put_text(PAGE, &text("With macros", blocks, 1))
                .unwrap();
            let doc = store.text(PAGE).unwrap().unwrap().doc;
            let Block::Macro(it) = &adf::read(&doc)[0] else {
                panic!("a macro");
            };
            let html = r#"<p><a href="https://example.com/o">Secret</a></p>"#;
            let at = Utc::now() - TimeDelta::hours(hours);
            keep(it, PAGE, &doc, html, store, at).unwrap();
        });
        tells(&mut app, WikiEvent::Changed(vec![PAGE]));
        assert_eq!(has_label(&mut app, "Secret"), shows, "{hours}");
    }
}

/// What the copy can't answer goes to Confluence, or stays the link that it is.
#[gpui_kit::test]
fn a_query_for_jira(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let (seen, _) = confluence(
        &mut app,
        Ok(r#"<p><a href="https://example.com/a">From Confluence</a></p>"#),
    );
    let jql = "assignee in membersOf(\"admins\")";
    show(
        &mut app,
        vec![list_card(jql), makro("jira", &[("jqlQuery", jql)])],
    );
    assert!(is_on_screen(&mut app, "needs-jira"));
    assert_eq!(*seen.lock().unwrap(), ["jira"]);
    assert!(has_label(&mut app, "From Confluence"));
}

#[gpui_kit::test]
fn a_lost_space_of_jira(cx: &mut TestAppContext) {
    let mut app = open(cx);
    jira_is_copied(&mut app);
    let (_, answer) = confluence(
        &mut app,
        Ok(r#"<p><a href="https://example.com/a">12 secret things</a></p>"#),
    );
    let jql = "assignee in membersOf(\"admins\")";
    show(
        &mut app,
        vec![
            makro("jira", &[("jqlQuery", jql)]),
            makro("jira", &[("jqlQuery", "order by Rank"), ("count", "true")]),
        ],
    );
    assert!(has_label(&mut app, "12 secret things"));
    assert!(has_label(&mut app, "5 work items"));
    *answer.lock().unwrap() = Err(Asked::Offline);
    let all = [1, 2, 3, 4, 5];
    store(&mut app, |store| store.remove_work_items(&all).unwrap());
    news(&mut app, changed(&all));
    app.wait(REST * 2);
    settle(&mut app);
    assert!(!has_label(&mut app, "12 secret things"));
    assert!(!has_label(&mut app, "5 work items"));
}

/// Whether a screen reader comes past this line, which can be in a macro.
fn is_heard(app: &mut TestApp, words: &str) -> bool {
    VisualTestContext::from_window(app.handle, app.cx).simulate_accessibility_activation();
    app.window(|window, _| window.refresh());
    let tree = app.window(|window, _| window.debug_a11y_tree_json().expect("a tree"));
    tree.contains(&format!("\"{words}\""))
}

/// A page that others show something of.
fn source(app: &mut TestApp, words: &str, number: u64) {
    let excerpt = with_body(makro("excerpt", &[]), json!([line(words)]));
    wiki(app, |store| {
        let content = Content {
            version: Some(version(number)),
            ..content(50, "Rules")
        };
        store.put_content(&[content]).unwrap();
        let blocks = vec![excerpt, line("The rest")];
        store.put_text(50, &text("Rules", blocks, number)).unwrap();
    });
}

#[gpui_kit::test]
fn shows_another_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    source(&mut app, "Old words", 1);
    let blocks = vec![
        makro("excerpt-include", &[("", "Rules")]),
        makro("include", &[("", "Rules")]),
        makro("include", &[("", "Nowhere")]),
    ];
    show(&mut app, blocks);
    assert!(has_label(&mut app, "Excerpt from Rules"));
    assert!(has_label(&mut app, "Included page Rules"));
    assert!(is_heard(&mut app, "Old words") && is_heard(&mut app, "The rest"));
    assert!(has_label(
        &mut app,
        "There is no page called “Nowhere” here, or you can't see it."
    ));
    // The page that it comes from changes.
    source(&mut app, "New words", 2);
    tells(&mut app, WikiEvent::Changed(vec![50]));
    assert!(is_heard(&mut app, "New words"));
    assert!(!is_heard(&mut app, "Old words"));
    // And this person loses it.
    wiki(&mut app, |store| store.remove(&[50]).unwrap());
    tells(&mut app, WikiEvent::Gone(vec![50]));
    assert!(!is_heard(&mut app, "New words") && !has_label(&mut app, "Excerpt from Rules"));
}

#[gpui_kit::test]
fn labels_go_to_their_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let labelled = |id: u64, labels: &[&str]| Content {
        extras: Some(Extras {
            labels: labels.iter().map(|it| it.to_string()).collect(),
            ..Extras::default()
        }),
        ..content(id, &format!("Page {id}"))
    };
    put(
        &mut app,
        &[labelled(50, &["tax", "vat"]), labelled(51, &["vat"])],
    );
    show(&mut app, vec![makro("popular-labels", &[])]);
    assert!(has_label(&mut app, "Popular labels, 2 labels"));
    assert!(has_label(&mut app, "vat, used 2 times") && has_label(&mut app, "tax, used once"));
    // One stop for Tab, and the arrows go on.
    tab_to(&mut app, ("macro-label", 0_usize));
    press(&mut app, "right");
    press(&mut app, "enter");
    settle(&mut app);
    let labels = crate::wiki::screens::WikiScreen::Labels {
        space: None,
        label: Some("tax".into()),
    };
    let now = crate::wiki::tests::here(&mut app);
    assert!(now == crate::screens::Screen::Wiki(labels));
}

#[gpui_kit::test]
fn people_in_a_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store
            .put_people(&[("sam".into(), "Sam Sample".into())])
            .unwrap();
    });
    let (asked, _) = confluence(&mut app, Err(Asked::Offline));
    show(&mut app, vec![makro("profile", &[("user", "sam")])]);
    assert!(has_label(&mut app, "Sam Sample"));
    assert!(asked.lock().unwrap().is_empty());
    click_id(&mut app, ("macro-person-name", 0_usize));
    let sam = crate::wiki::screens::WikiScreen::Person { id: "sam".into() };
    let now = crate::wiki::tests::here(&mut app);
    assert!(now == crate::screens::Screen::Wiki(sam));
}

/// Confluence saves some macros in a line of their own. They show as any other.
#[gpui_kit::test]
fn people_and_excerpts_alone_in_a_line(cx: &mut TestAppContext) {
    let mut app = open(cx);
    source(&mut app, "One line", 1);
    wiki(&mut app, |store| {
        store
            .put_people(&[("sam".into(), "Sam Sample".into())])
            .unwrap();
    });
    let in_line = |mut it: Value| {
        it["type"] = "inlineExtension".into();
        json!({"type": "paragraph", "content": [it]})
    };
    let bare = [("", "Rules"), ("nopanel", "true")];
    let blocks = vec![
        in_line(makro("profile-picture", &[("User", "sam")])),
        in_line(makro("excerpt-include", &bare)),
    ];
    show(&mut app, blocks);
    assert!(is_on_screen(&mut app, "macro-people"));
    assert!(has_label(&mut app, "Excerpt from Rules"));
}

fn picture(number: u64, name: &str) -> FileOf {
    FileOf {
        page: PAGE,
        ..file(number, name, "image/png")
    }
}

/// Page 9 with these files, and what is asked about them.
fn show_files(app: &mut TestApp, files: Vec<FileOf>, blocks: Vec<Value>) -> Arc<Fake> {
    let fake = Arc::new(Fake::default());
    files.iter().for_each(|it| fake.has(&it.id, png()));
    show(app, vec![line("Before")]);
    let ask = fake.clone() as Arc<dyn AskFiles>;
    on_page(app, |page, cx| {
        let ask = ask.clone();
        page.media.update(cx, |media, _| media.ask = Some(ask));
    });
    with(app, |shell, _, _| {
        *shell.wiki.macros.files.borrow_mut() = Some(ask);
    });
    wiki(app, |store| {
        store.put_files(&files).unwrap();
        store
            .put_text(PAGE, &text("With macros", blocks, 1))
            .unwrap();
    });
    tells(app, WikiEvent::Changed(vec![PAGE]));
    fake
}

/// One stop for Tab, the arrows go through it, and a press opens the picture with the others.
#[gpui_kit::test]
fn a_gallery_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let mut files: Vec<_> = (0..30)
        .map(|at| picture(at, &format!("p{at:02}.png")))
        .collect();
    files[1].about.comment = "The roof".into();
    let blocks = vec![makro("gallery", &[("title", "Holiday")]), line("After")];
    show_files(&mut app, files, blocks);
    assert!(has_label(&mut app, "Holiday, 30 pictures"));
    assert!(has_label(&mut app, "p01.png, The roof"));
    assert!(!is_on_screen(&mut app, ("gallery-picture", 24_usize)));
    tab_to(&mut app, ("gallery-picture", 0_usize));
    press(&mut app, "right");
    let has_focus = |app: &mut TestApp, at: usize| {
        app.window(|window, _| window.find(("gallery-picture", at)).focused() == Some(true))
    };
    assert!(has_focus(&mut app, 1));
    press(&mut app, "left");
    press(&mut app, "end");
    assert!(has_focus(&mut app, 23));
    press(&mut app, "tab");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(is_on_screen(&mut app, ("gallery-picture", 29_usize)));
    assert!(has_focus(&mut app, 24), "the first new one");
    // Someone deletes it.
    wiki(&mut app, |store| {
        store.remove_files(&["att24".into()]).unwrap()
    });
    tells(&mut app, WikiEvent::Changed(vec![PAGE]));
    assert!(has_label(&mut app, "Holiday, 29 pictures"));
    assert!(has_focus(&mut app, 24), "the next one");
    // The first ones are above what is in view.
    resize(&mut app, 1200., 3000.);
    app.window(|window, cx| window.click(("gallery-picture", 1_usize), cx));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    assert!(has_label(&mut app, "2 of 29"));
}

/// Labels are asked for once, and then the list is worked out again.
#[gpui_kit::test]
fn files_of_a_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let files = vec![picture(1, "a.png"), picture(2, "b.png")];
    show(&mut app, vec![line("Before")]);
    let fake = Arc::new(Fake::default());
    let label = |id: &str, all: &[&str]| (id.into(), all.iter().map(|it| it.to_string()).collect());
    *fake.labels.lock().unwrap() = vec![label("att1", &["red"]), label("att2", &[])];
    with(&mut app, |shell, _, _| {
        *shell.wiki.macros.files.borrow_mut() = Some(fake.clone());
    });
    let blocks = vec![makro("attachments", &[("labels", "red")])];
    wiki(&mut app, |store| {
        store.put_files(&files).unwrap();
        store
            .put_text(PAGE, &text("With macros", blocks, 1))
            .unwrap();
    });
    tells(&mut app, WikiEvent::Changed(vec![PAGE]));
    settle(&mut app);
    assert!(has_label(&mut app, "Files on this page, 1 item"));
    app.click("macro-all-files");
    settle(&mut app);
    let page = with(&mut app, |shell, _, cx| {
        let list = shell.screens.view().unwrap().downcast::<FilesPage>();
        list.ok().unwrap().read(cx).page()
    });
    assert_eq!(page, Some(PAGE));
}

/// Sync never hears that a label changed, and an answer can fail. Also for an included page.
#[gpui_kit::test]
fn labels_from_elsewhere(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let fake = show_files(&mut app, vec![picture(1, "a.png")], vec![line("Before")]);
    let label = |all: &[&str]| -> (String, Vec<String>) {
        ("att1".into(), all.iter().map(|it| it.to_string()).collect())
    };
    wiki(&mut app, |store| {
        store.set_setting("sync.files_done", "yes").unwrap();
        let red = [label(&["red"])];
        store.put_file_labels(&red, chrono::Utc::now()).unwrap();
        let list = makro("attachments", &[("labels", "red")]);
        let others = [content(50, "Rules"), content(51, "Another")];
        store.put_content(&others).unwrap();
        let there = FileOf {
            page: 50,
            ..file(2, "b.png", "image/png")
        };
        store.put_files(&[there]).unwrap();
        let rules = text("Rules", vec![list.clone()], 1);
        store.put_text(50, &rules).unwrap();
        let blocks = vec![list, makro("include", &[("", "Rules")])];
        let own = text("With macros", blocks, 1);
        store.put_text(PAGE, &own).unwrap();
    });
    let wait = Duration::from_secs(60);
    fake.fails(Some(Asked::SlowDown { wait }));
    tells(&mut app, WikiEvent::Changed(vec![PAGE]));
    assert!(has_label(&mut app, "Files on this page, 1 item"));
    let unknown = "Jirst doesn't know the labels of all these files yet.";
    assert!(is_heard(&mut app, unknown));
    *fake.labels.lock().unwrap() = vec![label(&[]), ("att2".into(), vec!["red".into()])];
    fake.fails(None);
    // Working them out again doesn't ask before that.
    let asks = || *fake.label_asks.lock().unwrap();
    for _ in 0..3 {
        tells(&mut app, WikiEvent::People);
    }
    app.wait(wait / 2);
    settle(&mut app);
    assert_eq!(asks(), 2, "one for each page");
    app.wait(wait);
    settle(&mut app);
    assert_eq!(asks(), 4);
    assert!(!has_label(&mut app, "Files on this page, 1 item"));
    assert!(!is_heard(&mut app, unknown));
    // They change while another page is open.
    go(&mut app, 51);
    settle(&mut app);
    *fake.labels.lock().unwrap() = vec![label(&["red"]), ("att2".into(), Vec::new())];
    go(&mut app, PAGE);
    settle(&mut app);
    assert!(has_label(&mut app, "Files on this page, 1 item"));
    let nothing = "There are no files here.";
    assert!(is_heard(&mut app, nothing), "in the included page");
}

/// Cards say what they go to, and nothing of a page that is gone stays.
#[gpui_kit::test]
fn cards(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let site = "https://example.atlassian.net/wiki";
    let url = format!("{site}/spaces/HR/pages/20/Plan");
    let card = |kind: &str, url: &str| json!({"type": kind, "attrs": {"url": url}});
    put(&mut app, &[below(20, "Plan", PAGE)]);
    wiki(&mut app, |store| {
        let doc = vec![line("Words of the plan")];
        store.put_text(20, &text("Plan", doc, 1)).unwrap();
    });
    show(
        &mut app,
        vec![
            card("blockCard", &url),
            card("embedCard", &url),
            card("embedCard", "https://www.youtube.com/watch?v=abc"),
        ],
    );
    assert!(is_on_screen(&mut app, "macro-link"));
    assert!(has_label(&mut app, "Included page Plan"));
    let video = "Web page, YouTube, https://www.youtube.com/watch?v=abc";
    assert!(has_label(&mut app, video));
    click_first(&mut app, "Plan");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(20));
    go(&mut app, PAGE);
    settle(&mut app);
    wiki(&mut app, |store| store.remove(&[20]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![20]));
    settle(&mut app);
    assert!(!has_label(&mut app, "Included page Plan"));
    assert!(!has_label(&mut app, "Plan"));
    assert!(has_label(&mut app, LinkTo::MISSING));
}

/// A comment shows them as the page does.
#[gpui_kit::test]
fn cards_in_a_comment(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let url = |id: u64| format!("https://example.atlassian.net/wiki/spaces/HR/pages/{id}/Plan");
    let card = |kind: &str, id: u64| json!({"type": kind, "attrs": {"url": url(id)}});
    put(
        &mut app,
        &[below(20, "Plan", PAGE), below(21, "Notes", PAGE)],
    );
    let comment = Comment {
        id: 200,
        page: PAGE,
        parent: None,
        by: Some("kim".into()),
        at: at(9),
        version: version(1),
        doc: json!({"type": "doc", "version": 1,
            "content": [card("blockCard", 21), card("embedCard", 20)]}),
        likes: None,
        liked: None,
        about: None,
    };
    wiki(&mut app, |store| {
        let plan = text("Plan", vec![line("Words of the plan")], 1);
        store.put_text(20, &plan).unwrap();
        store.comments_are_read(PAGE).unwrap();
    });
    show(&mut app, vec![line("Before")]);
    // The copy takes no comments of a page that it doesn't have.
    wiki(&mut app, |store| {
        store.put_comments(&[comment]).unwrap();
    });
    tells(&mut app, WikiEvent::Changed(vec![PAGE]));
    assert!(is_on_screen(&mut app, "macro-link"));
    assert!(has_label(&mut app, "Included page Plan"));
}

/// A card is one line of the text, so what comes after it in the same block keeps its own words.
#[gpui_kit::test]
fn a_card_in_columns(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let card = json!({"type": "blockCard", "attrs": {"url": "https://example.com/a"}});
    let column = |content: Value| json!({"type": "layoutColumn", "attrs": {"width": 50}, "content": content});
    let columns = json!({"type": "layoutSection", "content": [
        column(json!([card, line("Below the card")])), column(json!([line("Beside")]))]});
    show(&mut app, vec![columns]);
    assert!(is_on_screen(&mut app, "macro-web"));
    assert!(reads(&mut app, "Below the card"));
    assert!(reads(&mut app, "Beside"));
}

/// For an export: a new result isn't asked for again, and an old one is better than none.
#[gpui_kit::test]
fn plain_results(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let (seen, answer) = confluence(&mut app, Ok("<p>Result</p>"));
    let all = (0..6).map(|at| makro("network", &[("max", &at.to_string())]));
    let all: Vec<_> = all.collect();
    let doc = json!({"type": "doc", "version": 1, "content": all});
    let results = |app: &mut TestApp, page: u64| {
        let plain = with(app, |shell, _, cx| {
            Plain::new(shell, chrono_tz::Tz::UTC, cx)
        });
        plain.results(page, &doc, &|| false)
    };
    wiki(&mut app, |store| {
        store
            .put_text(4, &text("Below it", all.clone(), 1))
            .unwrap();
        store.put_text(3, &text("Links", all.clone(), 1)).unwrap();
    });
    // More than go at once.
    let count = |all: Vec<(Macro, Vec<Block>)>, words: &str| {
        let has = |blocks: &[Block]| {
            let mut has = false;
            jirst_core::adf::each_part(blocks, &mut |part| {
                if let jirst_core::adf::Part::Text(_, text) = part {
                    has |= jirst_core::adf::words(text) == words;
                }
            });
            has
        };
        all.iter().filter(|it| has(&it.1)).count()
    };
    assert_eq!(count(results(&mut app, 4), "Result"), 6);
    assert_eq!(seen.lock().unwrap().len(), 6);
    assert_eq!(results(&mut app, 4).len(), 6);
    assert_eq!(seen.lock().unwrap().len(), 6);

    *answer.lock().unwrap() = Err(Asked::Offline);
    wiki(&mut app, |store| {
        for it in jirst_core::adf::read(&doc) {
            if let jirst_core::adf::Block::Macro(it) = it {
                keep(&it, 3, &doc, "<p>Before</p>", store, at(0)).unwrap();
            }
        }
    });
    assert_eq!(count(results(&mut app, 3), "Before"), 6);
    assert_eq!(seen.lock().unwrap().len(), 12);
}

const ME: &str = "70121:sam";

/// On page 2, for Kim.
fn theirs(id: u64, words: &str, days: i64) -> ActionItem {
    // Confluence gives the start of the day.
    let due = Utc::now().date_naive().and_time(chrono::NaiveTime::MIN);
    let due = due.and_utc() + TimeDelta::days(days);
    ActionItem {
        id,
        page: 2,
        local: format!("t{id}"),
        doc: json!({"type": "doc", "version": 1, "content": [line(words)]}),
        done: false,
        assigned: Some("kim".into()),
        due: Some(due),
        by: Some("kim".into()),
        at: at(id as i64),
        done_by: None,
        done_at: None,
    }
}

/// What Confluence says about action items. `None` without a connection.
fn answers(app: &mut TestApp, tasks: Option<Vec<ActionItem>>) -> Arc<Made> {
    let made = Arc::new(Made::default());
    *made.tasks.lock().unwrap() = tasks;
    let around = made.clone();
    with(app, move |shell, _, _| shell.wiki.around = Some(around));
    made
}

fn task_report() -> Value {
    makro("tasks-report-macro", &[("spaces", "currentSpace()")])
}

fn rest(app: &mut TestApp) {
    for _ in 0..3 {
        app.wait(REST);
        settle(app);
    }
}

/// `None` when the row isn't there.
fn is_ticked(app: &mut TestApp, id: u64) -> Option<bool> {
    app.window(|window, _| {
        let tick = window.try_find(ElementId::from(format!("report-tick-{id}")))?;
        tick.checked()
    })
}

fn edits(app: &mut TestApp) -> Vec<(i64, String, bool)> {
    app.wait(Duration::from_millis(300));
    settle(app);
    let all = wiki(app, |store| store.edits().unwrap());
    all.iter()
        .map(|it| (it.id, it.about.clone(), it.is_on()))
        .collect()
}

#[gpui_kit::test]
fn task_ticked_elsewhere(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let made = answers(
        &mut app,
        Some(vec![theirs(1, "Call Bob", -3), theirs(2, "Write", 3)]),
    );
    show(&mut app, vec![task_report()]);
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 1), Some(false));
    assert!(has_label(&mut app, "Task report, 2 items"));
    let day = crate::releases::date((Utc::now() - TimeDelta::days(3)).date_naive());
    assert!(has_label(&mut app, &format!("{day}, overdue")));
    // Someone else does one. After a minute it isn't there any more.
    *made.tasks.lock().unwrap() = Some(vec![theirs(1, "Call Bob", -3)]);
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 2), Some(false));
    app.wait(Duration::from_secs(61));
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 2), None);
    assert_eq!(is_ticked(&mut app, 1), Some(false));
}

/// It goes to its own page, keeps its row, and another press takes it back.
#[gpui_kit::test]
fn tick_in_a_report(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let made = answers(&mut app, Some(vec![theirs(1, "Call Bob", 3)]));
    show(&mut app, vec![task_report()]);
    rest(&mut app);
    // The box makes its own focus handle, which only a screen reader hears of.
    let has_keyboard = |app: &mut TestApp| {
        VisualTestContext::from_window(app.handle, app.cx).simulate_accessibility_activation();
        app.window(|window, _| window.refresh());
        let tree = app.window(|window, _| window.debug_a11y_tree_json().expect("a tree"));
        let tree: Value = serde_json::from_str(&tree).unwrap();
        let on = tree["gpui_focus"].as_str().map(|id| &tree["nodes"][id]);
        on.is_some_and(|it| it.to_string().contains("report-tick-1"))
    };
    let mut tabs = 0;
    while !has_keyboard(&mut app) {
        press(&mut app, "tab");
        tabs += 1;
        assert!(tabs < 60, "Tab never comes to the box");
    }
    press(&mut app, "space");
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 1), Some(true));
    let sent = edits(&mut app);
    assert_eq!((&*sent[0].1, sent[0].2), ("t1", true));
    // It arrives, and what Confluence said before that doesn't undo it.
    *made.tasks.lock().unwrap() = None;
    wiki(&mut app, |store| _ = store.drop_edit(sent[0].0).unwrap());
    says(&mut app, WikiEvent::Edits);
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 1), Some(true));
    // The keyboard is still on it.
    press(&mut app, "space");
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 1), Some(false));
}

#[gpui_kit::test]
fn refused_tick_in_a_report(cx: &mut TestAppContext) {
    let mut app = open(cx);
    answers(&mut app, Some(vec![theirs(1, "Call Bob", 3)]));
    show(&mut app, vec![task_report()]);
    rest(&mut app);
    click_id(&mut app, "report-tick-1");
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 1), Some(true));
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::NoTask);
        store.stand_in_answer(2, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 1), Some(false));
}

/// Then there are those that the copy has, and it says so.
#[gpui_kit::test]
fn task_report_without_a_connection(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let made = answers(&mut app, None);
    let mine = ActionItem {
        assigned: Some(ME.into()),
        ..theirs(1, "Mine", 3)
    };
    wiki(&mut app, |store| {
        store.replace_tasks(std::slice::from_ref(&mine)).unwrap();
    });
    show(&mut app, vec![task_report()]);
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 1), Some(false));
    let why = "Only tasks that you have or gave. Can't reach Confluence.";
    assert!(has_label(&mut app, why));
    *made.tasks.lock().unwrap() = Some(vec![mine, theirs(2, "Theirs", 3)]);
    click_id(&mut app, "macro-again");
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 2), Some(false));
    assert!(!has_label(&mut app, why));
    // A page that this person lost takes its tasks along, also those that Confluence named.
    *made.tasks.lock().unwrap() = None;
    wiki(&mut app, |store| store.remove(&[2]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![2]));
    rest(&mut app);
    assert_eq!(is_ticked(&mut app, 1), None);
    assert_eq!(is_ticked(&mut app, 2), None);
}

fn shared(words: &str) -> Value {
    json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "abc", "localId": "s"},
        "content": [line(words)]})
}

fn copy_of_it() -> Value {
    json!({"type": "syncBlock", "attrs": {"resourceId": "confluence-page/50/abc", "localId": "c"}})
}

/// Page 50 with the source.
fn synced_page(app: &mut TestApp, words: &str, number: u64) {
    wiki(app, |store| {
        let content = Content {
            version: Some(version(number)),
            ..content(50, "Terms")
        };
        store.put_content(&[content]).unwrap();
        let text = text("Terms", vec![shared(words)], number);
        store.put_text(50, &text).unwrap();
    });
}

#[gpui_kit::test]
fn synced_source_changes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    synced_page(&mut app, "Thirty days", 1);
    show(&mut app, vec![copy_of_it()]);
    assert!(is_heard(&mut app, "Thirty days") && is_heard(&mut app, "From Terms"));
    assert!(is_heard(&mut app, "Edit in browser"));
    synced_page(&mut app, "Sixty days", 2);
    tells(&mut app, WikiEvent::Changed(vec![50]));
    assert!(is_heard(&mut app, "Sixty days"));
    assert!(!is_heard(&mut app, "Thirty days"));
}

#[gpui_kit::test]
fn synced_from_a_restricted_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    synced_page(&mut app, "Thirty days", 1);
    show(&mut app, vec![copy_of_it()]);
    assert!(is_heard(&mut app, "Thirty days"));
    // Someone who may only look at the source can't change it there.
    wiki(&mut app, |store| {
        let content = Content {
            operations: Some(vec!["read".into()]),
            ..content(50, "Terms")
        };
        store.put_content(&[content]).unwrap();
    });
    tells(&mut app, WikiEvent::Changed(vec![50]));
    assert!(is_heard(&mut app, "Thirty days"));
    assert!(!is_heard(&mut app, "Edit in browser"));
    // And of one that this person lost nothing stays, not even its title.
    wiki(&mut app, |store| store.remove(&[50]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![50]));
    settle(&mut app);
    assert!(!is_heard(&mut app, "Thirty days") && !is_heard(&mut app, "From Terms"));
    assert!(is_heard(&mut app, "This text lives in another place."));
}

/// A page shows a source in a work item, and a work item one on a page.
#[gpui_kit::test]
fn synced_between_jira_and_confluence(cx: &mut TestAppContext) {
    let mut app = open(cx);
    synced_page(&mut app, "Thirty days", 1);
    let described = |id: u64, block: Value| {
        let text = json!({"type": "doc", "version": 1, "content": [block]});
        item(id, TO_DO, json!({"description": text}))
    };
    let source = json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "xyz", "localId": "s"},
        "content": [line("Bring a ladder")]});
    // A work item with the same source as the page, which the copies aren't about.
    let mut items = [
        described(1, source),
        described(2, copy_of_it()),
        described(3, shared("Of a work item")),
    ];
    for it in &mut items {
        it.updated = Utc::now() + TimeDelta::seconds(5);
    }
    store(&mut app, |store| store.save_work_items(&items).unwrap());
    news(&mut app, changed(&[1, 2, 3]));
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "xyz", "localId": "c"}});
    show(&mut app, vec![copy, copy_of_it()]);
    assert!(is_heard(&mut app, "Bring a ladder") && is_heard(&mut app, "From AB-1"));
    let site = with(&mut app, |shell, _, _| {
        shell.session().credentials.site.to_string()
    });
    follow(&mut app, &format!("{site}/browse/AB-2"), How::Side);
    settle(&mut app);
    assert!(is_heard(&mut app, "Thirty days") && is_heard(&mut app, "From Terms"));
    wiki(&mut app, |store| store.remove(&[50]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![50]));
    settle(&mut app);
    assert!(!is_heard(&mut app, "Thirty days") && !is_heard(&mut app, "From Terms"));
    assert!(!is_heard(&mut app, "Of a work item"));
    assert!(is_heard(&mut app, "This text lives in another place."));
}
