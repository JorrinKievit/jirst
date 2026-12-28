//! All spaces, a space without an overview and the blog.

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{Entity, Focusable, TestAppContext, px, size, test::TestWindowExt};
use jirst_core::wiki::{
    Content, Kind, Life, Space, WikiEvent,
    edits::{Why, WikiState},
};
use serde_json::json;

use super::{
    blog::BlogView,
    links::How,
    page_tests::{SITE, content, follow, line, main, open as fill, says, side, text, wiki},
    screens::WikiScreen,
    space::{SpaceView, blog, overview},
    spaces::{Show, SpacesView},
    tests::{go, here, page, with},
};
use crate::{
    board::tests::{click_in_menu, has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
};

const SPACES: Screen = Screen::Wiki(WikiScreen::Spaces);

fn space(id: u64, name: &str) -> Space {
    Space {
        id,
        key: format!("K{id}"),
        name: name.into(),
        personal: false,
        archived: false,
        description: String::new(),
        home: None,
        categories: Some(Vec::new()),
        starred: Some(false),
        operations: None,
    }
}

fn put_spaces(app: &mut TestApp, all: &[Space]) {
    wiki(app, |store| store.put_spaces(all).unwrap());
    says(app, WikiEvent::Spaces);
}

fn put(app: &mut TestApp, all: &[Content]) {
    wiki(app, |store| store.put_content(all).unwrap());
}

/// On the side of Confluence, with everything copied: the space of `page_tests` and these.
fn start<'a>(cx: &'a mut TestAppContext, all: &[Space]) -> TestApp<'a> {
    let mut app = fill(cx);
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap();
        store.put_spaces(all).unwrap();
    });
    app
}

fn view<V: gpui_kit::Render>(app: &mut TestApp) -> Entity<V> {
    with(app, |shell, _, _| {
        shell.screens.view().unwrap().downcast().unwrap()
    })
}

fn names(app: &mut TestApp) -> Vec<String> {
    let list = view::<SpacesView>(app);
    app.cx.read(|cx| list.read(cx).names())
}

fn choose(app: &mut TestApp, show: Show) {
    let list = view::<SpacesView>(app);
    app.window(|_, cx| list.update(cx, |list, cx| list.choose(show, cx)));
    app.settle();
}

fn focus<V: gpui_kit::Render + Focusable>(app: &mut TestApp) {
    let list = view::<V>(app);
    app.window(|window, cx| list.read(cx).focus_handle(cx).focus(window, cx));
    app.settle();
}

fn top(app: &mut TestApp, id: &str) -> gpui_kit::Pixels {
    app.window(|window, _| window.find(id.to_string()).bounds().top())
}

#[gpui_kit::test]
fn three_hundred_spaces(cx: &mut TestAppContext) {
    let all: Vec<_> = (100..400)
        .map(|id| space(id, &format!("Space {id}")))
        .collect();
    let mut app = start(cx, &all);
    go(&mut app, SPACES);
    assert_eq!(names(&mut app).len(), 301);
    assert_eq!(names(&mut app)[0], "People", "by name");
    let drawn = app.window(|window, _| {
        let there = |id: &u64| window.try_find(format!("wiki-space-{id}")).is_some();
        (100..400).filter(there).count()
    });
    assert!(drawn > 5 && drawn < 60, "{drawn}");
    app.click("filter-spaces");
    type_text(&mut app, "39 space");
    let wanted = ["139", "239", "339"].into_iter().map(String::from);
    let mut wanted: Vec<_> = wanted.chain((390..400).map(|it| it.to_string())).collect();
    wanted.iter_mut().for_each(|it| *it = format!("Space {it}"));
    assert_eq!(names(&mut app), wanted);
    // Nothing that matches says so, and there is a way back.
    type_text(&mut app, "zz");
    assert!(is_on_screen(&mut app, "no-spaces"));
    app.click("clear-space-filters");
    assert_eq!(names(&mut app).len(), 301);
}

#[gpui_kit::test]
fn archived_only_when_asked(cx: &mut TestAppContext) {
    let all = [
        Space {
            archived: true,
            starred: Some(true),
            ..space(20, "Old")
        },
        Space {
            personal: true,
            ..space(21, "Sam")
        },
        Space {
            starred: Some(true),
            ..space(22, "Sales")
        },
    ];
    let mut app = start(cx, &all);
    go(&mut app, SPACES);
    assert_eq!(names(&mut app), ["People", "Sales", "Sam"]);
    for (show, wanted) in [
        (Show::Starred, vec!["Sales"]),
        (Show::Team, vec!["People", "Sales"]),
        (Show::Personal, vec!["Sam"]),
        (Show::Archived, vec!["Old"]),
    ] {
        choose(&mut app, show);
        assert_eq!(names(&mut app), wanted, "{show:?}");
    }
}

#[gpui_kit::test]
fn categories(cx: &mut TestAppContext) {
    let with = |id, name: &str, all: &[&str]| Space {
        categories: Some(all.iter().map(|it| it.to_string()).collect()),
        ..space(id, name)
    };
    let all = [
        with(20, "One", &["it", "open"]),
        with(21, "Two", &["it"]),
        with(22, "Three", &[]),
    ];
    let mut app = start(cx, &all);
    go(&mut app, SPACES);
    app.click("space-category");
    // The space of `page_tests` has categories that Jirst doesn't know yet.
    for label in [
        "All categories",
        "it (2)",
        "open (1)",
        "Jirst is still getting categories",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
    press(&mut app, "escape");
    app.click("category-20-0");
    assert_eq!(names(&mut app), ["One", "Two"]);
    // The last space leaves it while someone looks.
    put_spaces(&mut app, &[with(20, "One", &[]), with(21, "Two", &[])]);
    assert!(is_on_screen(&mut app, "no-spaces"));
    app.click("clear-space-filters");
    assert_eq!(names(&mut app).len(), 4);
}

/// It shows at once, is saved, and doesn't take the space away from under the pointer.
#[gpui_kit::test]
fn star_in_the_list(cx: &mut TestAppContext) {
    let all = [
        Space {
            starred: Some(true),
            ..space(20, "One")
        },
        space(21, "Two"),
    ];
    let mut app = start(cx, &all);
    go(&mut app, SPACES);
    choose(&mut app, Show::Starred);
    app.click("star-space-20");
    assert_eq!(
        wiki(&mut app, |it| it.space(20).unwrap().unwrap().starred),
        Some(false)
    );
    assert!(has_label(&mut app, "Star this space: One"));
    assert_eq!(names(&mut app), ["One"]);
    // Also when the sidebar takes the star away.
    choose(&mut app, Show::Team);
    app.click("star-space-20");
    choose(&mut app, Show::Starred);
    with(&mut app, |shell, _, cx| {
        shell.star_wiki_space(20, false, cx)
    });
    app.settle();
    says(&mut app, WikiEvent::Spaces);
    assert!(has_label(&mut app, "Star this space: One"));
    assert_eq!(names(&mut app), ["One"]);
    choose(&mut app, Show::Team);
    choose(&mut app, Show::Starred);
    assert!(names(&mut app).is_empty());
}

/// The list, the screen of a space and the sidebar say the same about it.
#[gpui_kit::test]
fn refused_star(cx: &mut TestAppContext) {
    let mut app = start(cx, &[space(20, "One")]);
    for (screen, star) in [(SPACES, "star-space-20"), (overview(20), "star-open-space")] {
        go(&mut app, screen);
        app.click(star);
        let says_star = |app: &mut TestApp| {
            app.window(|window, _| window.find(star).label().unwrap().to_string())
        };
        assert_eq!(says_star(&mut app), "Remove star: One");
        wiki(&mut app, |store| {
            let refused = WikiState::Refused(Why::Said("No".into()));
            store.stand_in_answer(20, &refused, None).unwrap();
        });
        says(&mut app, WikiEvent::Edits);
        says(&mut app, WikiEvent::Changed(vec![20]));
        assert_eq!(says_star(&mut app), "Star this space: One");
    }
}

/// A click can come after the news and before the next frame.
#[gpui_kit::test]
fn click_on_a_space_that_went(cx: &mut TestAppContext) {
    let mut app = start(cx, &[space(20, "One")]);
    go(&mut app, SPACES);
    let list = view::<SpacesView>(&mut app);
    app.window(|window, cx| {
        list.update(cx, |list, cx| {
            list.open(99, How::Here, window, cx);
            list.open_menu(99, Default::default(), window, cx);
        })
    });
    app.settle();
    assert_eq!(here(&mut app), SPACES);
}

#[gpui_kit::test]
fn still_copying_or_gone(cx: &mut TestAppContext) {
    let mut app = fill(cx);
    go(&mut app, overview(20));
    assert!(has_label(
        &mut app,
        "The overview isn't here yet. Jirst is still copying Confluence."
    ));
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap()
    });
    says(&mut app, WikiEvent::Spaces);
    assert!(has_label(
        &mut app,
        "This space is gone, or you can't see it. It was deleted, or someone limited who can see \
         it."
    ));
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let all: Vec<_> = (100..130)
        .map(|id| space(id, &format!("Space {id}")))
        .collect();
    let mut app = start(cx, &all);
    go(&mut app, SPACES);
    app.click("filter-spaces");
    type_text(&mut app, "space");
    press(&mut app, "down");
    let cursor = |app: &mut TestApp| {
        let list = view::<SpacesView>(app);
        app.cx.read(|cx| list.read(cx).cursor())
    };
    assert_eq!(cursor(&mut app), Some(100));
    press(&mut app, "right");
    assert_eq!(cursor(&mut app), Some(101));
    // One line down, and back.
    press(&mut app, "down");
    let below = cursor(&mut app).unwrap();
    assert!(below > 102, "{below}");
    assert!(top(&mut app, &format!("wiki-space-{below}")) > top(&mut app, "wiki-space-101"));
    press(&mut app, "up");
    assert_eq!(cursor(&mut app), Some(101));
    press(&mut app, "end");
    assert_eq!(cursor(&mut app), Some(129));
    press(&mut app, "shift-f10");
    assert!(has_label(&mut app, "Open blog"));
    press(&mut app, "escape");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), overview(129));

    // As a list it goes line by line, also after a restart.
    go(&mut app, SPACES);
    app.click("spaces-as-list");
    app.restart();
    focus::<SpacesView>(&mut app);
    press(&mut app, "home");
    press(&mut app, "down");
    assert_eq!(cursor(&mut app), Some(100), "People is the first");
}

/// A narrow window has fewer cards beside each other, and the buttons stay.
#[gpui_kit::test]
fn narrow(cx: &mut TestAppContext) {
    let all: Vec<_> = (100..130)
        .map(|id| space(id, &format!("Space {id}")))
        .collect();
    let mut app = start(cx, &all);
    go(&mut app, SPACES);
    let window = app.handle;
    gpui_kit::VisualTestContext::from_window(window, app.cx)
        .simulate_resize(size(px(720.), px(640.)));
    app.settle();
    app.window(|_, _| {});
    app.settle();
    let (left, right) = app.window(|window, _| {
        let card = window.find("wiki-space-100").bounds();
        (card.left(), card.right())
    });
    assert!(
        right <= px(720.) && right - left >= px(200.),
        "{left:?} {right:?}"
    );
    assert!(is_on_screen(&mut app, "spaces-as-list"));
    // A long category doesn't push the spaces down.
    let long = Space {
        categories: Some(vec![
            "Everything of the department of sales and support".into(),
        ]),
        ..space(100, "Space 100")
    };
    put_spaces(&mut app, &[long]);
    let before = top(&mut app, "wiki-space-7");
    app.click("category-100-0");
    assert_eq!(names(&mut app), ["Space 100"]);
    assert_eq!(top(&mut app, "wiki-space-100"), before);
    let (first, last) = (
        top(&mut app, "filter-spaces"),
        top(&mut app, "spaces-as-list"),
    );
    assert_eq!(first, last, "one line");
    let right = app.window(|window, _| window.find("spaces-as-list").bounds().right());
    assert!(right <= px(720.), "{right:?}");
}

/// What the keyboard is on comes into view, also after the pointer moved the list.
#[gpui_kit::test]
fn cursor_stays_in_view(cx: &mut TestAppContext) {
    let all: Vec<_> = (100..400)
        .map(|id| space(id, &format!("Space {id}")))
        .collect();
    let mut app = start(cx, &all);
    app.window(|window, _| window.activate_window());
    go(&mut app, SPACES);
    focus::<SpacesView>(&mut app);
    press(&mut app, "end");
    assert!(is_on_screen(&mut app, "wiki-space-399"));
    app.click("spaces-as-list");
    app.settle();
    assert!(is_on_screen(&mut app, "wiki-space-399"));
    app.click("filter-spaces");
    let list = view::<SpacesView>(&mut app);
    app.window(|_, cx| list.update(cx, |list, cx| list.scroll_up(cx)));
    app.settle();
    assert!(!is_on_screen(&mut app, "wiki-space-399"));
    press(&mut app, "tab");
    for _ in 0..12 {
        if app.window(|window, cx| list.focus_handle(cx).is_focused(window)) {
            break;
        }
        press(&mut app, "tab");
    }
    assert!(is_on_screen(&mut app, "wiki-space-399"));
}

/// "Try again" shows the overview when the copy has it.
#[gpui_kit::test]
fn copy_that_opens_again(cx: &mut TestAppContext) {
    let home = Space {
        home: Some(1),
        ..space(7, "People")
    };
    let mut app = start(cx, &[home]);
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    go(&mut app, overview(7));
    assert!(has_label(
        &mut app,
        "Jirst can't read this space. It is still in Confluence."
    ));
    with(&mut app, |shell, _, _| shell.wiki.copy.open_again());
    for _ in 0..40 {
        if app.window(|window, _| window.find("space-act").focused() == Some(true)) {
            break;
        }
        press(&mut app, "tab");
    }
    press(&mut app, "enter");
    assert_eq!(here(&mut app), page("1"));
    let in_page = with(&mut app, |shell, window, cx| {
        shell.wiki_focus(cx).unwrap().is_focused(window)
    });
    assert!(in_page);
}

/// The page is the overview, with one editor and one place for "Back".
#[gpui_kit::test]
fn overview_is_its_page(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        &[Space {
            home: Some(1),
            starred: Some(false),
            ..space(7, "People")
        }],
    );
    go(&mut app, SPACES);
    app.click("wiki-space-7");
    assert_eq!(here(&mut app), page("1"));
    // Its name, star and menu are on top.
    app.click("star-open-space");
    assert_eq!(
        wiki(&mut app, |it| it.space(7).unwrap().unwrap().starred),
        Some(true)
    );
    assert!(has_label(&mut app, "Remove star: People"));
    app.click("open-space-menu");
    assert!(has_label(&mut app, "Open blog"));
    assert!(!has_label(&mut app, "Open overview"), "it is open");
    press(&mut app, "escape");
    // Going to it again is no step.
    go(&mut app, overview(7));
    with(&mut app, |shell, window, cx| shell.back(window, cx));
    assert_eq!(here(&mut app), SPACES);
    // Another page has none of that.
    go(&mut app, page("2"));
    assert!(!is_on_screen(&mut app, "star-open-space"));
}

#[gpui_kit::test]
fn no_overview(cx: &mut TestAppContext) {
    let mut app = start(cx, &[space(20, "Bare")]);
    go(&mut app, overview(20));
    assert_eq!(here(&mut app), overview(20));
    assert!(has_label(
        &mut app,
        "This space has no overview. What is in it is in the sidebar. An administrator of the \
         space can choose a page as its overview, in the space settings."
    ));
    // It has one that this person can't see.
    put_spaces(
        &mut app,
        &[Space {
            home: Some(30),
            ..space(20, "Bare")
        }],
    );
    let _ = view::<SpaceView>(&mut app);
    assert!(has_label(
        &mut app,
        "You can't see the overview of this space. Someone limited who can see that page. The \
         rest of the space is in the sidebar."
    ));
    // And then they can.
    put(
        &mut app,
        &[Content {
            space: 20,
            ..content(30, "Welcome")
        }],
    );
    says(&mut app, WikiEvent::Tree(20));
    assert_eq!(here(&mut app), page("30"));
    assert_eq!(main(&mut app), Some(30));
}

fn at(day: i64) -> DateTime<Utc> {
    // The middle of a month and a day, so the time zone doesn't matter.
    "2026-06-15T12:00:00Z".parse::<DateTime<Utc>>().unwrap() + TimeDelta::days(day)
}

fn post(id: u64, day: i64) -> Content {
    Content {
        kind: Kind::Blog,
        parent: None,
        made: Some(at(day)),
        made_by: Some("kim".into()),
        ..content(id, &format!("Post {id}"))
    }
}

#[gpui_kit::test]
fn long_blog(cx: &mut TestAppContext) {
    let mut app = start(cx, &[]);
    let all: Vec<_> = (0..3_000)
        .map(|it| post(1_000 + it, it as i64 / 3))
        .collect();
    put(&mut app, &all);
    wiki(&mut app, |store| {
        let start = text("Post 3999", vec![line("We have a new office")], 1);
        store.put_text(3_999, &start).unwrap();
    });
    go(&mut app, blog(7));
    let drawn = app.window(|window, _| {
        let there = |id: &u64| window.try_find(format!("post-{id}")).is_some();
        (1_000..4_000).filter(there).collect::<Vec<_>>()
    });
    assert!(drawn.len() < 30 && drawn.contains(&3_999), "{drawn:?}");
    // The texts come a moment later, without moving anything.
    app.window(|_, _| {});
    app.settle();
    let label = app.window(|window, _| {
        let post = window.find("post-3999");
        (
            post.label().unwrap().to_string(),
            post.description().map(|it| it.to_string()),
        )
    });
    assert!(label.0.starts_with("Post 3999, Kim, "), "{label:?}");
    assert_eq!(label.1.as_deref(), Some("We have a new office"));

    // A new one above doesn't move what someone reads.
    focus::<BlogView>(&mut app);
    press(&mut app, "end");
    assert!(is_on_screen(&mut app, "post-1000"));
    let before = top(&mut app, "post-1001");
    put(&mut app, &[post(9_000, 2_000)]);
    says(&mut app, WikiEvent::Tree(7));
    assert_eq!(top(&mut app, "post-1001"), before);
    press(&mut app, "home");
    assert!(is_on_screen(&mut app, "post-9000"));
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), page("3999"));

    // Straight to a month, and the arrow keys go on from there.
    go(&mut app, blog(7));
    app.window(|window, cx| window.blur(cx));
    app.click("go-to-month");
    click_in_menu(&mut app, "January 2029");
    assert!(is_on_screen(&mut app, "post-3885"), "the last day of it");
    assert!(!is_on_screen(&mut app, "post-3999"));
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), page("3884"));
}

#[gpui_kit::test]
fn posts_that_come_and_go(cx: &mut TestAppContext) {
    let mut app = start(cx, &[]);
    go(&mut app, blog(7));
    assert!(is_on_screen(&mut app, "no-posts"));
    let draft = Content {
        status: Life::Draft,
        ..post(12, 3)
    };
    put(&mut app, &[post(10, 0), post(11, 40), draft]);
    says(&mut app, WikiEvent::Tree(7));
    assert!(is_on_screen(&mut app, "post-10"));
    assert!(!is_on_screen(&mut app, "post-12"));
    for month in ["June 2026", "July 2026"] {
        assert!(has_label(&mut app, month), "{month}");
    }
    // The text comes after the post, also while something else is open.
    let said = |app: &mut TestApp| {
        app.window(|_, _| {});
        app.settle();
        app.window(|window, _| {
            let post = window.find("post-10");
            post.description().map(|it| it.to_string())
        })
    };
    assert_eq!(
        said(&mut app).as_deref(),
        Some("The text isn't on this computer yet.")
    );
    wiki(&mut app, |store| {
        let doc = json!({"type": "doc", "version": 1, "content": [line("Now it is")]});
        let text = jirst_core::wiki::Text {
            doc,
            ..text("Post 10", vec![], 1)
        };
        store.put_text(10, &text).unwrap();
    });
    go(&mut app, page("2"));
    says(&mut app, WikiEvent::Changed(vec![10]));
    go(&mut app, blog(7));
    assert_eq!(said(&mut app).as_deref(), Some("Now it is"));
    wiki(&mut app, |store| {
        let text = text("Post 10", vec![line("And newer")], 2);
        store.put_text(10, &text).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![10]));
    assert_eq!(said(&mut app).as_deref(), Some("And newer"));

    // A text that can't be read says so, and comes after the next news.
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    says(&mut app, WikiEvent::Edits);
    assert!(
        said(&mut app)
            .unwrap()
            .starts_with("Jirst can't read this text")
    );
    says(&mut app, WikiEvent::Tree(7));
    said(&mut app);
    assert_eq!(said(&mut app).as_deref(), Some("And newer"));

    // Without a connection sync says nothing, and a new title shows all the same.
    wiki(&mut app, |store| {
        store.rename(10, "Better", Utc::now()).unwrap()
    });
    with(&mut app, |shell, _, cx| shell.send_wiki_edits(cx));
    app.settle();
    let label = app.window(|window, _| window.find("post-10").label().unwrap().to_string());
    assert!(label.starts_with("Better, "), "{label}");

    // One that this person may not see any more goes at once, also behind another screen.
    focus::<BlogView>(&mut app);
    press(&mut app, "home");
    let hidden = view::<BlogView>(&mut app);
    go(&mut app, page("2"));
    wiki(&mut app, |store| store.remove(&[11]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![11]));
    assert_eq!(app.cx.read(|cx| hidden.read(cx).ids()), [10]);
    go(&mut app, blog(7));
    assert!(!is_on_screen(&mut app, "post-11"));
    focus::<BlogView>(&mut app);
    press(&mut app, "alt-enter");
    assert_eq!(side(&mut app), Some(10));
    assert_eq!(here(&mut app), blog(7));
}

#[gpui_kit::test]
fn addresses(cx: &mut TestAppContext) {
    let mut app = start(cx, &[space(20, "Bare")]);
    for (path, to) in [
        ("/spaces/HR/overview", page("1")),
        ("/spaces/k20/overview", overview(20)),
        ("/spaces/HR/blog", blog(7)),
    ] {
        follow(&mut app, &format!("{SITE}/wiki{path}"), How::Here);
        assert_eq!(here(&mut app), to, "{path}");
    }
}

/// After the palette the arrow keys go through the posts, and "Back" to the list of spaces too.
#[gpui_kit::test]
fn keyboard_goes_along(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        &[Space {
            key: "~70121sam".into(),
            personal: true,
            ..space(21, "Sam")
        }],
    );
    put(&mut app, &[post(10, 0), post(11, 1)]);
    go(&mut app, page("2"));
    press(&mut app, "secondary-k");
    type_text(&mut app, "blog of this space");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), blog(7));
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), page("10"));
    press(&mut app, "secondary-k");
    type_text(&mut app, "overview of this space");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), page("1"));
    press(&mut app, "secondary-k");
    type_text(&mut app, "personal space");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), overview(21));
    go(&mut app, SPACES);
    focus::<SpacesView>(&mut app);
    press(&mut app, "enter");
    assert_eq!(here(&mut app), page("1"));
    with(&mut app, |shell, window, cx| shell.back(window, cx));
    press(&mut app, "enter");
    assert_eq!(here(&mut app), page("1"));
}
