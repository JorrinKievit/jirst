//! The palette in Confluence, the page "Search" and the labels.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use gpui_kit::{
    Entity, Modifiers, Role, TestAppContext,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    query::{Choice, FieldFilter, Test},
    wiki::{
        Asked, Content, Extras, FileOf, Kind, Space, Store, Text, Version, WikiEvent,
        calls::search::Rows,
        find::{Filters, KIND, Marked, Of, PERSON, Row, Search, Sort, UNDER},
    },
};

use super::{
    page_tests::{
        choose_command, click_with, content, line, main, open, resize, says, settle, side, text,
        wiki, with,
    },
    results::Results,
    screens::WikiScreen,
    search::SearchPage,
};
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
    window_tabs::tests::tabs,
};

const TYPED: Duration = Duration::from_millis(100);
const ASKED: Duration = Duration::from_millis(600);
const READ: Duration = Duration::from_secs(2);

fn labelled(id: u64, title: &str, labels: &[&str]) -> Content {
    Content {
        extras: Some(Extras {
            labels: labels.iter().map(|it| it.to_string()).collect(),
            ..Extras::default()
        }),
        ..content(id, title)
    }
}

fn put(store: &mut Store, page: Content, words: &str) {
    let text: Text = text(&page.title, vec![line(words)], 1);
    store.put_content(std::slice::from_ref(&page)).unwrap();
    store.put_text(page.id, &text).unwrap();
}

/// On the side of Confluence, with a few more pages: one with an accent, two with the word "ladder",
/// of which one only in its text, and a file.
fn start(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        put(
            store,
            labelled(10, "Café in the harbour", &["food", "harbour"]),
            "Coffee from eight",
        );
        put(
            store,
            labelled(11, "Ladder rules", &["safety", "harbour"]),
            "Hold it with two hands",
        );
        put(
            store,
            labelled(12, "Roof work", &["safety"]),
            "Nobody goes up without a ladder",
        );
        let file = FileOf {
            id: "att20".into(),
            page: 11,
            name: "ladder-photo.png".into(),
            media: "m20".into(),
            kind: "image/png".into(),
            version: Version {
                number: 1,
                at: chrono::Utc::now(),
            },
            about: Default::default(),
        };
        store.put_files(&[file]).unwrap();
        store.set_setting("sync.lists_done", "yes").unwrap();
    });
    app.click("side-confluence");
    says(&mut app, WikiEvent::Changed(vec![10, 11, 12]));
    settle(&mut app);
    app
}

/// Puts this in the place of Confluence, and counts how often it is asked.
fn answers(
    app: &mut TestApp,
    answer: impl Fn(&Search, Option<&str>) -> Result<Rows, Asked> + Send + Sync + 'static,
) -> Arc<AtomicUsize> {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    with(app, |shell, _, cx| {
        shell.wiki.finder.update(cx, |finder, _| {
            finder.ask = Some(Arc::new(move |search: &Search, next: Option<&str>| {
                count.fetch_add(1, Ordering::Relaxed);
                answer(search, next)
            }));
        });
    });
    asked
}

fn comment(id: u64, title: &str) -> Row {
    Row {
        of: Of::Comment { id, page: Some(11) },
        title: Marked {
            text: title.into(),
            marks: Vec::new(),
        },
        piece: None,
        above: Vec::new(),
        space: Some("People".into()),
        changed: None,
        by: None,
        emoji: None,
        address: None,
    }
}

fn palette_rows(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window.find_all_by_role(Role::ListBoxOption).into_iter();
        all.filter_map(|it| Some(it.label()?.to_string())).collect()
    })
}

fn has(rows: &[String], start: &str) -> bool {
    rows.iter().any(|it| it.starts_with(start))
}

fn look_in_palette(app: &mut TestApp, words: &str) -> Vec<String> {
    if !is_on_screen(app, "palette") {
        press(app, "secondary-k");
        settle(app);
    }
    press(app, "secondary-a");
    press(app, "backspace");
    type_text(app, words);
    palette_rows(app)
}

fn page(app: &mut TestApp) -> Entity<SearchPage> {
    with(app, |shell, _, _| {
        shell.screens.view().unwrap().downcast().ok().unwrap()
    })
}

fn results(app: &mut TestApp) -> Entity<Results> {
    let page = page(app);
    app.cx.read(|cx| page.read(cx).results().clone())
}

fn titles(app: &mut TestApp) -> Vec<String> {
    let results = results(app);
    app.cx.read(|cx| results.read(cx).titles())
}

/// Opens the page "Search" with these words.
fn search(app: &mut TestApp, words: &str) {
    let words = words.to_string();
    with(app, |shell, window, cx| {
        shell.search_confluence(Some(words), window, cx);
    });
    app.wait(TYPED);
    settle(app);
}

fn show(app: &mut TestApp, of: Search) {
    let page = page(app);
    with(app, |_, window, cx| {
        page.update(cx, |page, cx| page.show(of, window, cx));
    });
    settle(app);
}

#[gpui_kit::test]
fn in_the_palette(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let rows = look_in_palette(&mut app, "ladder");
    // The title before the text, and what is on this side before the rest.
    let at = |start: &str| rows.iter().position(|it| it.starts_with(start));
    assert!(
        at("Ladder rules, Page, People") < at("Roof work"),
        "{rows:?}"
    );
    assert!(at("Roof work").is_some() && at("ladder-photo.png, Ladder rules").is_some());
    assert!(has(&rows, "Search Confluence for “ladder”"));
    // Spaces by name and key, and people.
    assert!(has(&look_in_palette(&mut app, "hr"), "People, HR"));
    assert!(has(&look_in_palette(&mut app, "sam"), "Sam"));
    press(&mut app, "enter");
    settle(&mut app);
    let here = with(&mut app, |shell, _, _| {
        shell.screens.here.clone().unwrap().screen
    });
    let sam = WikiScreen::Person { id: "sam".into() };
    assert_eq!(here, Screen::Wiki(sam));

    // A space opens here, with its tree. From there its labels are in its menu.
    look_in_palette(&mut app, "hr");
    press(&mut app, "enter");
    settle(&mut app);
    let here = |app: &mut TestApp| {
        with(app, |shell, _, _| {
            shell.screens.here.clone().unwrap().screen
        })
    };
    assert_eq!(here(&mut app), super::tests::page("1"), "its overview");
    app.click("space-menu");
    crate::board::tests::click_in_menu(&mut app, "Labels");
    settle(&mut app);
    let labels = WikiScreen::Labels {
        space: Some("7".into()),
        label: None,
    };
    assert_eq!(here(&mut app), Screen::Wiki(labels));

    // The best one opens, and later it is in the list before anything is typed. Not while it is the
    // open one.
    look_in_palette(&mut app, "roof");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(12));
    app.wait(READ);
    settle(&mut app);
    press(&mut app, "secondary-k");
    settle(&mut app);
    // The tree in the sidebar has it too, without its space.
    assert!(!has(&palette_rows(&mut app), "Roof work, Page"));
    press(&mut app, "escape");
    app.click("open-space");
    settle(&mut app);
    press(&mut app, "secondary-k");
    settle(&mut app);
    assert!(has(&palette_rows(&mut app), "Roof work, Page"));

    // From Jira too, below the work items.
    press(&mut app, "escape");
    app.click("side-jira");
    let rows = look_in_palette(&mut app, "ladder");
    assert!(has(&rows, "Ladder rules"));
}

#[gpui_kit::test]
fn per_letter(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // Each letter has its own answer at once, so there is no older one to come later.
    press(&mut app, "secondary-k");
    settle(&mut app);
    for (letters, is_there) in [("l", true), ("la", true), ("lax", false), ("la", true)] {
        press(&mut app, "secondary-a");
        app.window(|window, cx| window.input(letters, cx));
        let rows = palette_rows(&mut app);
        assert_eq!(has(&rows, "Ladder rules"), is_there, "{letters}: {rows:?}");
    }
    press(&mut app, "escape");
    press(&mut app, "escape");

    // On the page the answers come from another thread, and the last question wins.
    search(&mut app, "roof");
    let page = page(&mut app);
    with(&mut app, |_, window, cx| {
        for words in ["café", "ladder"] {
            let filters = Filters {
                words: words.into(),
                titles_only: true,
                ..Filters::default()
            };
            page.update(cx, |page, cx| {
                page.show(Search::Filters(filters), window, cx)
            });
        }
    });
    assert_eq!(titles(&mut app), ["Ladder rules", "ladder-photo.png"]);
}

#[gpui_kit::test]
fn accents(cx: &mut TestAppContext) {
    let mut app = start(cx);
    for words in ["cafe", "CAFÉ", "Cafe\u{301}"] {
        assert!(has(
            &look_in_palette(&mut app, words),
            "Café in the harbour"
        ));
    }
    press(&mut app, "escape");
    press(&mut app, "escape");
    search(&mut app, "cafe");
    assert_eq!(titles(&mut app), ["Café in the harbour"]);
}

#[gpui_kit::test]
fn strange_input(cx: &mut TestAppContext) {
    let mut app = start(cx);
    for words in [
        "\"", "*", "NOT", "(", "\"lad", "AND OR", "\\", "ladder (", "???",
    ] {
        look_in_palette(&mut app, words);
        press(&mut app, "escape");
        press(&mut app, "escape");
        search(&mut app, words);
        assert!(!is_on_screen(&mut app, "cql-problem"), "{words}");
    }
    // A star needs a letter before it. That is said, and what was there before is no answer to it.
    for before in ["", "ladder"] {
        search(&mut app, before);
        search(&mut app, "*hum");
        assert!(titles(&mut app).is_empty(), "{before}");
        let results = results(&mut app);
        assert!(app.cx.read(|cx| results.read(cx).error.is_some()));
        assert!(!has_label(&mut app, "3 results"), "{before}");
    }
    // Only what someone writes as CQL can be wrong. Confluence isn't asked about it, so nothing
    // says that it is looking.
    let words = Filters {
        words: "ladder".into(),
        ..Filters::default()
    };
    show(&mut app, Search::Filters(words));
    show(&mut app, Search::Cql("type = ".into()));
    assert!(is_on_screen(&mut app, "cql-problem"));
    app.wait(ASKED);
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "confluence-says"));
    show(
        &mut app,
        Search::Cql("type = page and title ~ ladder".into()),
    );
    assert!(!is_on_screen(&mut app, "cql-problem"));
    assert_eq!(titles(&mut app), ["Ladder rules"]);
}

#[gpui_kit::test]
fn restricted_page(cx: &mut TestAppContext) {
    let mut app = start(cx);
    answers(&mut app, |_, _| {
        Ok(Rows {
            rows: vec![comment(30, "Re: Ladder rules")],
            next: None,
        })
    });
    look_in_palette(&mut app, "ladder rules");
    press(&mut app, "enter");
    settle(&mut app);
    app.wait(READ);
    settle(&mut app);
    search(&mut app, "ladder");
    app.wait(ASKED);
    settle(&mut app);
    let all = titles(&mut app);
    for title in ["Ladder rules", "ladder-photo.png", "Re: Ladder rules"] {
        assert!(all.contains(&title.to_string()), "{title}: {all:?}");
    }
    press(&mut app, "secondary-k");
    settle(&mut app);
    assert!(has(&palette_rows(&mut app), "Ladder rules"));
    wiki(&mut app, |store| {
        store.remove(&[11]).unwrap();
    });
    says(&mut app, WikiEvent::Gone(vec![11]));
    // At once: the copy isn't read again yet.
    assert!(!has(&palette_rows(&mut app), "Ladder rules"));
    assert_eq!(titles(&mut app), ["Roof work"]);
    assert!(!has(&look_in_palette(&mut app, "ladder"), "Ladder rules"));
    app.wait(READ);
    settle(&mut app);
    assert_eq!(titles(&mut app), ["Roof work"]);
}

#[gpui_kit::test]
fn restricted_while_asking(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // Confluence answers with what it knew before the page was gone.
    answers(&mut app, |_, _| {
        let page = Row {
            of: Of::Content {
                id: 11,
                kind: Kind::Page,
                live: false,
            },
            ..comment(11, "Ladder rules")
        };
        Ok(Rows {
            rows: vec![page, comment(30, "Re: Ladder rules")],
            next: None,
        })
    });
    search(&mut app, "ladder");
    wiki(&mut app, |store| store.remove(&[11]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![11]));
    app.wait(ASKED);
    settle(&mut app);
    assert_eq!(titles(&mut app), ["Roof work"]);
}

#[gpui_kit::test]
fn restricted_while_reading(cx: &mut TestAppContext) {
    let mut app = start(cx);
    search(&mut app, "ladder");
    let finder = with(&mut app, |shell, _, _| shell.wiki.finder.clone());
    app.cx
        .update(|cx| finder.update(cx, |finder, cx| finder.read_now(cx)));
    while !app.cx.read(|cx| finder.read(cx).is_in_store()) {
        assert!(app.cx.executor().tick());
    }
    // The page stays in this copy, as in a reading that began before it left.
    app.cx.update(|cx| {
        finder.update(cx, |it, cx| it.hear(&WikiEvent::Gone(vec![11]), cx));
    });
    settle(&mut app);
    assert!(
        app.cx
            .read(|cx| finder.read(cx).known().unwrap().get(11).is_none())
    );
    assert_eq!(titles(&mut app), ["Roof work"]);
}

#[gpui_kit::test]
fn offline(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // Without sync there is no Confluence to ask.
    search(&mut app, "ladder");
    assert_eq!(
        titles(&mut app),
        ["Ladder rules", "ladder-photo.png", "Roof work"]
    );
    app.wait(ASKED);
    settle(&mut app);
    let offline = "Can't reach Confluence, so these are only the results on this computer.";
    assert!(has_label(&mut app, offline));
    assert_eq!(titles(&mut app).len(), 3);

    // Back again, someone asks once more. What the copy has already isn't there twice.
    let asked = answers(&mut app, |_, _| {
        let known = Row {
            of: Of::Content {
                id: 11,
                kind: Kind::Page,
                live: false,
            },
            ..comment(11, "Ladder rules")
        };
        Ok(Rows {
            rows: vec![known, comment(30, "Re: Ladder rules")],
            next: Some("/next".into()),
        })
    });
    app.click("search-again");
    settle(&mut app);
    let first = [
        "Ladder rules",
        "ladder-photo.png",
        "Roof work",
        "Re: Ladder rules",
    ];
    assert_eq!(titles(&mut app), first);
    assert_eq!(asked.load(Ordering::Relaxed), 1);

    // The next ones don't come, and that is said next to the button.
    answers(&mut app, |_, _| Err(Asked::Offline));
    app.click("more-of-confluence");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "no-more"));
    assert_eq!(titles(&mut app), first);

    // A login that stopped working says so, in the place where the rest would be.
    answers(&mut app, |_, _| Err(Asked::SignIn));
    search(&mut app, "roof");
    app.wait(ASKED);
    settle(&mut app);
    assert!(is_on_screen(&mut app, "search-sign-in"));
}

/// With `count` more pages about a crane.
fn cranes(app: &mut TestApp, count: u64) {
    wiki(app, |store| {
        for id in 100..100 + count {
            put(store, content(id, &format!("Crane {id}")), "Up");
        }
    });
    says(app, WikiEvent::Changed((100..100 + count).collect()));
    app.wait(READ);
    settle(app);
}

#[gpui_kit::test]
fn asks_again_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx);
    cranes(&mut app, 40);
    let asked = answers(&mut app, |_, _| Err(Asked::Offline));
    search(&mut app, "crane");
    app.wait(ASKED);
    settle(&mut app);
    // Said above the list too, because the reason is far below.
    assert!(has_label(&mut app, "40 results, can't reach Confluence"));
    assert!(!is_on_screen(&mut app, "search-again"), "out of view");
    press(&mut app, "down");
    press(&mut app, "end");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "search-again"));
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(asked.load(Ordering::Relaxed), 2);
}

#[gpui_kit::test]
fn nothing_here_and_more_there(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let asked = answers(&mut app, |_, _| {
        Ok(Rows {
            rows: Vec::new(),
            next: Some("/next".into()),
        })
    });
    search(&mut app, "zeppelin");
    app.wait(ASKED);
    settle(&mut app);
    // It went on by itself for a while, and that isn't the same as "nothing".
    let before = asked.load(Ordering::Relaxed);
    assert!(before > 1 && !has_label(&mut app, "Confluence found nothing else."));
    app.click("look-on");
    settle(&mut app);
    assert!(asked.load(Ordering::Relaxed) > before);
}

#[gpui_kit::test]
fn back_to_the_result(cx: &mut TestAppContext) {
    let mut app = start(cx);
    search(&mut app, "ladder");
    for key in ["down", "end", "enter"] {
        press(&mut app, key);
    }
    settle(&mut app);
    assert_eq!(main(&mut app), Some(12));
    with(&mut app, |shell, window, cx| shell.back(window, cx));
    settle(&mut app);
    // The arrows go on from where it was.
    press(&mut app, "up");
    let results = results(&mut app);
    let on = app.cx.read(|cx| results.read(cx).at_cursor());
    assert_eq!(on.as_deref(), Some("ladder-photo.png"));
}

#[gpui_kit::test]
fn sorts_in_a_narrow_window(cx: &mut TestAppContext) {
    let mut app = start(cx);
    cranes(&mut app, 12);
    resize(&mut app, 560., 640.);
    search(&mut app, "crane");
    // While Confluence is asked, which makes the longest line.
    settle(&mut app);
    app.window(|window, _| {
        let page = window.find("wiki-search").bounds();
        assert!(window.find("sort-results").bounds().right() <= page.right());
    });
}

#[gpui_kit::test]
fn only_asks_when_someone_rests(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let heard = seen.clone();
    answers(&mut app, move |search, _| {
        heard.lock().unwrap().push(search.cql());
        Ok(Rows::default())
    });
    search(&mut app, "");
    for letter in ["l", "a", "d"] {
        type_text(&mut app, letter);
        app.wait(TYPED);
    }
    app.wait(ASKED);
    settle(&mut app);
    assert_eq!(*seen.lock().unwrap(), ["siteSearch ~ \"lad\""]);
    // What the copy knows for sure isn't asked.
    let kinds = Filters {
        fields: vec![FieldFilter {
            field: KIND.into(),
            test: Test::Any(vec![Some(Choice {
                name: "Pages".into(),
                ids: vec!["page".into()],
            })]),
        }],
        ..Filters::default()
    };
    show(&mut app, Search::Filters(kinds));
    app.wait(ASKED);
    settle(&mut app);
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(titles(&mut app).len() >= 6);
}

#[gpui_kit::test]
fn nothing_jumps(cx: &mut TestAppContext) {
    let mut app = start(cx);
    search(&mut app, "ladder");
    let before = titles(&mut app);
    // It would be the best one, but it came while someone looked.
    wiki(&mut app, |store| {
        put(store, content(13, "Ladder"), "Ladder ladder ladder");
    });
    says(&mut app, WikiEvent::Changed(vec![13]));
    app.wait(READ);
    settle(&mut app);
    let after = titles(&mut app);
    assert_eq!(after[..before.len()], before);
    assert!(after.contains(&"Ladder".to_string()));
    // The next search has it on top.
    search(&mut app, "roof");
    search(&mut app, "ladder");
    assert_eq!(titles(&mut app)[0], "Ladder");
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // From the palette, at the side of what is open.
    look_in_palette(&mut app, "roof");
    press(&mut app, "alt-enter");
    settle(&mut app);
    assert_eq!((main(&mut app), side(&mut app)), (None, Some(12)));
    with(&mut app, |shell, window, cx| shell.close_side(window, cx));

    look_in_palette(&mut app, "ladder");
    click_label(&mut app, "Search Confluence for “ladder”");
    app.wait(TYPED);
    settle(&mut app);
    assert_eq!(titles(&mut app).len(), 3);
    // The field has the keyboard, and the results are below it.
    let on = |app: &mut TestApp| {
        let results = results(app);
        app.cx.read(|cx| results.read(cx).at_cursor())
    };
    for (key, title) in [
        ("down", "Ladder rules"),
        ("down", "ladder-photo.png"),
        ("end", "Roof work"),
        ("down", "Roof work"),
        ("home", "Ladder rules"),
        ("up", "Ladder rules"),
        ("end", "Roof work"),
    ] {
        press(&mut app, key);
        assert_eq!(on(&mut app).as_deref(), Some(title), "{key}");
    }
    press(&mut app, "alt-enter");
    settle(&mut app);
    assert_eq!((main(&mut app), side(&mut app)), (None, Some(12)));
    // Alt with a click does the same.
    let first = app.window(|window, _| {
        let all = window.find_all_by_role(Role::Button).into_iter();
        let mut labels = all.filter_map(|it| Some(it.label()?.to_string()));
        labels.find(|it| it.starts_with("Ladder rules, Page"))
    });
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    click_with(&mut app, &first.unwrap(), alt);
    assert_eq!((main(&mut app), side(&mut app)), (None, Some(11)));
    with(&mut app, |shell, window, cx| shell.close_side(window, cx));
    let page = page(&mut app);
    with(&mut app, |_, window, cx| {
        page.update(cx, |page, cx| page.focus_field(window, cx));
    });
    press(&mut app, "down");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(11));
}

#[gpui_kit::test]
fn as_cql_and_back(cx: &mut TestAppContext) {
    let mut app = start(cx);
    search(&mut app, "ladder");
    app.click("titles-only");
    settle(&mut app);
    let both = ["Ladder rules", "ladder-photo.png"];
    assert_eq!(titles(&mut app), both);
    app.click("mode-cql");
    assert!(!is_on_screen(&mut app, "titles-only"));
    // The same search, and what someone writes there stays while they look at the filters.
    assert_eq!(titles(&mut app), both);
    press(&mut app, "end");
    type_text(&mut app, " and type = page");
    app.wait(TYPED);
    settle(&mut app);
    assert_eq!(titles(&mut app), ["Ladder rules"]);
    app.click("mode-filters");
    settle(&mut app);
    assert_eq!(titles(&mut app), both);
    app.click("mode-cql");
    settle(&mut app);
    assert_eq!(titles(&mut app), ["Ladder rules"]);

    // It is there again after a restart.
    app.restart();
    settle(&mut app);
    app.wait(TYPED);
    settle(&mut app);
    assert_eq!(titles(&mut app), ["Ladder rules"]);
}

#[gpui_kit::test]
fn saved_under_a_name(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // The title of a page isn't kept with it.
    let under = FieldFilter {
        field: UNDER.into(),
        test: Test::Any(vec![Some(Choice {
            name: "Long page (People)".into(),
            ids: vec!["2".into()],
        })]),
    };
    let filters = Filters {
        fields: vec![under],
        sort: Sort::Changed,
        ..Filters::default()
    };
    search(&mut app, "roof");
    show(&mut app, Search::Filters(filters));
    assert_eq!(titles(&mut app), ["Below it"]);
    assert!(has_label(&mut app, "Pages under: Long page (People)"));
    app.click("views");
    app.click("new-view");
    type_text(&mut app, "Mine");
    press(&mut app, "enter");
    press(&mut app, "escape");
    let kept = crate::board::tests::store(&mut app, |store| {
        let saved = store.setting("app.views.wiki-search.site").unwrap();
        saved.unwrap() + &store.setting("app.wiki_search").unwrap().unwrap()
    });
    assert!(
        kept.contains("Mine") && !kept.contains("Long page"),
        "{kept}"
    );

    search(&mut app, "roof");
    assert_eq!(titles(&mut app), ["Roof work"]);
    app.click("views");
    click_label(&mut app, "Mine");
    settle(&mut app);
    assert_eq!(titles(&mut app), ["Below it"]);
    assert!(has_label(&mut app, "Pages under: Long page (People)"));
}

#[gpui_kit::test]
fn unreadable_last_search(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let last = "{\"filters\": 7, \"of\": \"a newer Jirst\"}";
    crate::board::tests::store(&mut app, |store| {
        store.set_setting("app.wiki_search", last).unwrap();
    });
    with(&mut app, |shell, window, cx| {
        shell.search_confluence(None, window, cx);
    });
    settle(&mut app);
    let kept =
        crate::board::tests::store(&mut app, |store| store.setting("app.wiki_search").unwrap());
    assert_eq!(kept.as_deref(), Some(last));
}

#[gpui_kit::test]
fn space_that_left(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let read = |app: &mut TestApp| {
        says(app, WikiEvent::Spaces);
        app.wait(READ);
        settle(app);
    };
    wiki(&mut app, |store| {
        let space = Space {
            id: 8,
            key: "OLD".into(),
            name: "Yard".into(),
            home: None,
            ..store.spaces().unwrap().remove(0)
        };
        store.put_spaces(&[space]).unwrap();
    });
    read(&mut app);
    // Confluence finds it by its description, which the copy doesn't look in.
    answers(&mut app, |_, _| {
        let of = Of::Space { key: "OLD".into() };
        Ok(Rows {
            rows: vec![Row {
                of,
                ..comment(8, "Yard")
            }],
            next: None,
        })
    });
    search(&mut app, "roof");
    app.wait(ASKED);
    settle(&mut app);
    assert_eq!(titles(&mut app), ["Roof work", "Yard"]);
    wiki(&mut app, |store| store.remove_spaces(&[8]).unwrap());
    read(&mut app);
    assert_eq!(titles(&mut app), ["Roof work"]);
}

#[gpui_kit::test]
fn who_worked_on_it_is_asked(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let asked = answers(&mut app, |_, _| Ok(Rows::default()));
    search(&mut app, "");
    let filters = Filters {
        words: "roof".into(),
        titles_only: true,
        fields: vec![FieldFilter {
            field: PERSON.into(),
            test: Test::Any(vec![Some(Choice {
                name: "Kim".into(),
                ids: vec!["kim".into()],
            })]),
        }],
        ..Filters::default()
    };
    show(&mut app, Search::Filters(filters));
    app.wait(ASKED);
    settle(&mut app);
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    assert!(!titles(&mut app).is_empty());
    assert!(has_label(&mut app, "Confluence found nothing else."));
}

#[gpui_kit::test]
fn labels_before_the_first_round(cx: &mut TestAppContext) {
    let mut app = start(cx);
    choose_command(&mut app, "Browse labels");
    settle(&mut app);
    for label in ["food, used once", "harbour, used 2 times"] {
        assert!(has_label(&mut app, label), "{label}");
    }
    let partial = "Still getting labels. Some can be missing.";
    assert!(has_label(&mut app, partial));
    wiki(&mut app, |store| {
        store.set_setting("sync.extras_done", "yes").unwrap()
    });
    says(&mut app, WikiEvent::ExtrasComplete);
    app.wait(READ);
    settle(&mut app);
    assert!(!has_label(&mut app, partial));

    // One label, and then another one that goes with it.
    click_label(&mut app, "harbour, used 2 times");
    settle(&mut app);
    let is_there = |app: &mut TestApp, title: &str| {
        app.window(|window, _| {
            let all = window.find_all_by_role(Role::Button).into_iter();
            let mut labels = all.filter_map(|it| Some(it.label()?.to_string()));
            labels.any(|it| it.starts_with(&format!("{title}, Page")))
        })
    };
    assert!(is_there(&mut app, "Café in the harbour") && is_there(&mut app, "Ladder rules"));
    assert!(!is_there(&mut app, "Roof work"));
    click_label(&mut app, "Only with label safety too");
    settle(&mut app);
    assert!(is_there(&mut app, "Ladder rules") && !is_there(&mut app, "Café in the harbour"));
    click_label(&mut app, "Take away label harbour");
    settle(&mut app);
    assert!(is_there(&mut app, "Ladder rules") && is_there(&mut app, "Roof work"));
    // Each of them is a step back.
    press(&mut app, "alt-left");
    settle(&mut app);
    assert!(!is_there(&mut app, "Roof work"));
}

#[gpui_kit::test]
fn labels_of_one_space(cx: &mut TestAppContext) {
    let mut app = start(cx);
    wiki(&mut app, |store| {
        let mut spaces: Vec<Space> = store.spaces().unwrap();
        spaces.push(Space {
            id: 8,
            key: "DOCK".into(),
            name: "Dock".into(),
            home: None,
            ..spaces[0].clone()
        });
        store.put_spaces(&spaces).unwrap();
        let there = Content {
            space: 8,
            parent: None,
            ..labelled(14, "Crane", &["harbour", "steel"])
        };
        put(store, there, "Up and down");
        store.set_setting("sync.extras_done", "yes").unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    app.wait(READ);
    settle(&mut app);
    let labels = |space: Option<&str>| {
        Screen::Wiki(WikiScreen::Labels {
            space: space.map(String::from),
            label: None,
        })
    };
    with(&mut app, |shell, window, cx| {
        shell.go(labels(Some("8")), window, cx)
    });
    assert!(has_label(&mut app, "harbour, used once"));
    assert!(!has_label(&mut app, "food, used once"));
    // To all of them, from the keyboard.
    app.click("labels-of");
    type_text(&mut app, "all sp");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(has_label(&mut app, "harbour, used 3 times"));

    // The arrows go through them, also side by side.
    app.click("labels-by-size");
    click_label(&mut app, "food, used once");
    settle(&mut app);
    assert!(has_label(&mut app, "Take away label food"));
}

#[gpui_kit::test]
fn words_in_a_tab(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let rows = look_in_palette(&mut app, "ladder");
    let keys = app.cx.update(|cx| Modifiers::secondary_key(cx));
    click_with(&mut app, "Search Confluence for “ladder”", keys);
    app.wait(TYPED);
    settle(&mut app);
    let all = tabs(&mut app);
    assert!(
        all.len() == 2 && all[0].starts_with('*'),
        "{rows:?} {all:?}"
    );
    press(&mut app, "secondary-2");
    app.wait(ASKED);
    settle(&mut app);
    let all = titles(&mut app);
    assert!(all.contains(&"Ladder rules".to_string()), "{all:?}");
}
