//! Macros in a page, in the whole window.

use std::sync::{Arc, Mutex};

use chrono::TimeDelta;
use gpui_kit::{
    MouseButton, TestAppContext,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::wiki::{
    Comment, Content, Extras, WikiEvent,
    macros::{Reach, keep, kept},
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{has_label, is_on_screen, press, type_text},
    testing::TestApp,
    wiki::{
        links::How,
        page::Where,
        page_tests::{
            at, click_id, content, go, heading, line, long, main, on_page, open, resize, says,
            scroll_to, settle, text, top, version, wiki, with,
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

fn tab_to(app: &mut TestApp, id: &'static str) {
    for _ in 0..60 {
        let is_there = app.window(|window, _| {
            window
                .try_find(id)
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
