//! Details of a page, and related pages.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui_kit::{TestAppContext, test::TestWindowExt};
use jirst_core::wiki::{
    Extras, FileOf,
    calls::{
        people::{Account, FORMER},
        versions::Published,
    },
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press},
    testing::TestApp,
    wiki::{
        links::How,
        page_tests::{
            at, click_id, content, follow, go, heading, line, main, on_page, open, resize, says,
            settle, text, version, wiki, with,
        },
    },
};

const SITE: &str = "https://example.atlassian.net";

fn link(id: u64) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": "there",
        "marks": [{"type": "link", "attrs": {"href": format!("{SITE}/wiki/spaces/HR/pages/{id}")}}]}]})
}

/// What Confluence is asked, and what it answers from now on.
type Seen = Arc<Mutex<Vec<String>>>;

fn answer(
    app: &mut TestApp,
    views: Result<(u64, u64), Asked>,
    weeks: Result<Vec<u64>, Asked>,
) -> Seen {
    let seen = Seen::default();
    let (about_seen, weeks_seen) = (seen.clone(), seen.clone());
    let about = move |_, id| {
        about_seen.lock().unwrap().push(format!("about {id}"));
        let one = |number: u64, by: &str, comment: &str| Published {
            version: version(number),
            by: Some(by.into()),
            comment: comment.into(),
        };
        let gone = views.as_ref().err().filter(|it| **it == Asked::Offline);
        FromSite {
            views: views
                .clone()
                .map(|(views, viewers)| Views { views, viewers }),
            versions: match gone {
                Some(why) => Err(why.clone()),
                None => Ok(Versions {
                    all: vec![
                        one(3, "sam", "Half cents"),
                        one(2, "sam", ""),
                        one(1, "kim", ""),
                    ],
                    is_whole: true,
                    contributors: vec![("sam".into(), 2), ("kim".into(), 1)],
                    names: HashMap::from([
                        ("kim".into(), "Kim".into()),
                        ("sam".into(), FORMER.into()),
                    ]),
                    // Confluence leaves out Sam, and the copy knows the name.
                    accounts: vec![Account {
                        id: "sam".into(),
                        name: FORMER.into(),
                        is_app: false,
                        is_missing: true,
                    }],
                }),
            },
            level: Ok(Level {
                id: "1".into(),
                name: "Internal".into(),
                description: "Only for us".into(),
                guideline: String::new(),
                colour: "RED".into(),
            }),
        }
    };
    let weeks = move |id, from: &[DateTime<Utc>]| {
        weeks_seen
            .lock()
            .unwrap()
            .push(format!("weeks {id} {}", from.len()));
        weeks.clone()
    };
    with(app, |shell, _, _| {
        *shell.wiki.details.asks.borrow_mut() = Some(Asks {
            about: Arc::new(about),
            weeks: Arc::new(weeks),
        });
    });
    seen
}

fn labels_of(app: &mut TestApp, id: &'static str, count: usize) -> Vec<String> {
    app.window(|window, _| {
        let all = (0..count).filter_map(|at| window.try_find((id, at)));
        all.filter_map(|it| it.label().map(|it| it.to_string()))
            .collect()
    })
}

fn is_focused(app: &mut TestApp, focus: impl Fn(&PageView) -> FocusHandle) -> bool {
    with(app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        focus(page.read(cx)).is_focused(window)
    })
}

/// Page 2 with a link to 4, and pages 10 to 16 that link to page 2.
fn fill(app: &mut TestApp) {
    wiki(app, |store| {
        let words = vec![
            heading("One"),
            heading("Two"),
            line("word ".repeat(600).trim()),
            link(4),
        ];
        let mut long = content(2, "Long page");
        long.extras = Some(Extras {
            labels: vec!["vat".into()],
            ..Extras::default()
        });
        store.put_content(&[long]).unwrap();
        store.put_text(2, &text("Long page", words, 2)).unwrap();
        for id in 10..17 {
            let title = format!("From {id}");
            store.put_content(&[content(id, &title)]).unwrap();
            store.put_text(id, &text(&title, vec![link(2)], 1)).unwrap();
        }
        store
            .put_files(&[FileOf {
                id: "att1".into(),
                page: 2,
                name: "rates.xlsx".into(),
                kind: "application/x".into(),
                media: "m1".into(),
                version: version(1),
                about: Default::default(),
            }])
            .unwrap();
    });
}

#[gpui_kit::test]
fn everything_of_a_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    let seen = answer(&mut app, Ok((41, 7)), Ok(vec![0, 1, 2, 3, 4, 5, 6, 7]));
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    assert!(!is_on_screen(&mut app, "on-this-page-button"));
    // Nobody is asked until someone wants to know.
    assert!(seen.lock().unwrap().is_empty());
    click_id(&mut app, "page-details");
    settle(&mut app);
    // They take the place of the headings.
    assert!(is_on_screen(&mut app, "on-this-page-button"));
    // 603 words, at 265 a minute.
    assert!(has_label(&mut app, "2 min read, 603 words"));
    assert!(has_label(&mut app, "41 views by 7 viewers"));
    // What is only for a screen reader takes no room.
    let top = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().top())
    };
    assert!(top(&mut app, "details-title") - top(&mut app, "details") < px(16.));
    assert!(has_label(&mut app, "Kim, Owner"));
    assert!(has_label(&mut app, "Internal"));
    assert!(has_label(&mut app, "Sam, 2 versions"));
    assert!(has_label(&mut app, "Kim, 1 version"));
    let versions = labels_of(&mut app, "version", 5);
    assert_eq!(versions.len(), 3);
    assert!(versions[0].starts_with("Version 3 by Sam"));
    assert!(versions[0].ends_with("Half cents"));
    assert!(labels_of(&mut app, "details-file", 5)[0].starts_with("rates.xlsx"));
    assert_eq!(labels_of(&mut app, "link-out", 5), ["Below it, page"]);

    click_id(&mut app, "views-per-week");
    settle(&mut app);
    assert_eq!(*seen.lock().unwrap(), ["about 2", "weeks 2 8"]);

    // Within an hour nobody is asked again, and then the page itself says it too.
    go(&mut app, 4);
    assert!(!is_on_screen(&mut app, "details"));
    // "Back" shows the page as it was.
    press(&mut app, "alt-left");
    settle(&mut app);
    assert_eq!(
        on_page(&mut app, |page, _| (page.id, page.views)),
        (2, Some(41))
    );
    assert!(is_on_screen(&mut app, "details"));
    assert!(has_label(&mut app, "41 views by 7 viewers"));
    assert_eq!(seen.lock().unwrap().len(), 2);
}

/// Confluence says no to the views, and gives the rest.
#[gpui_kit::test]
fn views_refused(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    answer(&mut app, Err(Asked::NotAllowed), Ok(vec![]));
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    click_id(&mut app, "page-details");
    settle(&mut app);
    let refused = "Confluence doesn't show you the views of this page.";
    assert!(has_label(&mut app, refused));
    assert!(!is_on_screen(&mut app, "details-trouble"));
    assert!(has_label(&mut app, "Sam, 2 versions"));
}

/// Without a connection it says so, and tries again by itself.
#[gpui_kit::test]
fn offline(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    answer(&mut app, Err(Asked::Offline), Ok(vec![]));
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    click_id(&mut app, "page-details");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "details-trouble"));
    // The reason is where the views were going to be, and what the copy has is below it.
    let top = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().top())
    };
    assert!(top(&mut app, "details-trouble") < top(&mut app, "links-here"));
    assert!(is_on_screen(&mut app, "links-here"));
    click_id(&mut app, "ask-details-again");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "details-trouble"));
    let seen = answer(&mut app, Ok((1, 1)), Ok(vec![]));
    // The keyboard is on "Try again", which goes away.
    let is_at = |app: &mut TestApp| {
        app.window(|window, _| window.find("ask-details-again").focused() == Some(true))
    };
    let mut tabs = 0;
    while !is_at(&mut app) {
        press(&mut app, "tab");
        tabs += 1;
        assert!(tabs < 30, "Tab doesn't come there");
    }
    says(&mut app, WikiEvent::Problem(None));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "details-trouble"));
    assert!(has_label(&mut app, "1 view by 1 viewer"));
    assert_eq!(seen.lock().unwrap().len(), 1);
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "details"));
}

#[test]
fn kept_for_an_hour() {
    let kept = Kept {
        at: at(0),
        version: Some(at(-5)),
        said: Rc::new(FromSite {
            views: Err(Asked::Gone),
            versions: Err(Asked::Gone),
            level: Err(Asked::Gone),
        }),
        trouble: None,
        tries: 0,
    };
    let rest = |version, now| kept.is_good_for(Some(at(version)), at(now)).num_minutes();
    assert_eq!((rest(-5, 59), rest(-5, 60)), (1, 0));
    // Another version: soon, but not with every save of a live doc.
    assert_eq!((rest(-1, 0), rest(-1, 1)), (1, 0));
}

/// After trouble it waits longer each time, and at least as long as Confluence asks.
#[test]
fn waits_after_trouble() {
    let rest = |why: Asked, tries| {
        let said = FromSite {
            views: Ok(Views {
                views: 1,
                viewers: 1,
            }),
            versions: Err(why.clone()),
            level: Err(Asked::Gone),
        };
        let kept = Kept {
            at: at(0),
            version: None,
            trouble: said.trouble().cloned(),
            said: Rc::new(said),
            tries,
        };
        kept.is_good_for(Some(at(-1)), at(0)).num_minutes()
    };
    let waits = [1, 2, 3, 6, 7, 99].map(|tries| rest(Asked::Offline, tries));
    assert_eq!(waits, [1, 2, 4, 32, 60, 60]);
    let wait = Duration::from_secs(5 * 60);
    assert_eq!(rest(Asked::SlowDown { wait }, 1), 5);
}

/// What Confluence answers from now on.
fn says_now(app: &mut TestApp, said: FromSite) -> Seen {
    let seen = answer(app, Ok((1, 1)), Ok(vec![]));
    let asked = seen.clone();
    with(app, |shell, _, _| {
        let mut asks = shell.wiki.details.asks.borrow_mut();
        asks.as_mut().unwrap().about = Arc::new(move |_, id| {
            asked.lock().unwrap().push(format!("about {id}"));
            said.clone()
        });
    });
    seen
}

fn one_version(number: u64) -> Versions {
    Versions {
        all: vec![Published {
            version: version(number),
            by: Some("kim".into()),
            comment: String::new(),
        }],
        is_whole: true,
        contributors: vec![("kim".into(), 1)],
        names: HashMap::from([("kim".into(), "Kim".into())]),
        accounts: Vec::new(),
    }
}

/// Of an answer with trouble in one part, the rest shows. The part itself stays as it was, with why,
/// and it is asked again without anyone doing something.
#[gpui_kit::test]
fn trouble_in_a_part(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    answer(&mut app, Ok((41, 7)), Ok(vec![]));
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    click_id(&mut app, "page-details");
    settle(&mut app);
    click_id(&mut app, "views-per-week");
    settle(&mut app);
    let views = Ok(Views {
        views: 50,
        viewers: 9,
    });
    let refused = || Asked::Refused {
        status: 500,
        messages: vec![],
    };
    let seen = says_now(
        &mut app,
        FromSite {
            views,
            versions: Ok(one_version(5)),
            level: Err(refused()),
        },
    );
    publish(&mut app, 5);
    app.wait(Duration::from_secs(61));
    settle(&mut app);
    assert!(has_label(&mut app, "50 views by 9 viewers"));
    let shown = labels_of(&mut app, "version", 5);
    assert!(shown.len() == 1 && shown[0].starts_with("Version 5 by Kim"));
    assert!(has_label(&mut app, "Internal"));
    assert!(is_on_screen(&mut app, "details-trouble"));
    // The weeks go with the views.
    assert_eq!(*seen.lock().unwrap(), ["about 2", "weeks 2 8"]);

    let seen = says_now(
        &mut app,
        FromSite {
            views: Err(Asked::Offline),
            versions: Err(Asked::Offline),
            level: Err(Asked::Offline),
        },
    );
    app.wait(Duration::from_secs(61));
    settle(&mut app);
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(has_label(&mut app, "50 views by 9 viewers"));
    assert!(is_on_screen(&mut app, "details-trouble"));
    let seen = answer(&mut app, Ok((60, 9)), Ok(vec![]));
    app.wait(Duration::from_secs(121));
    settle(&mut app);
    assert_eq!(seen.lock().unwrap()[0], "about 2");
    assert!(has_label(&mut app, "60 views by 9 viewers"));
    assert!(!is_on_screen(&mut app, "details-trouble"));
}

/// Page 2 gets this version in the copy.
fn publish(app: &mut TestApp, number: u64) {
    wiki(app, |store| {
        let mut new = content(2, "Long page");
        new.version = Some(version(number));
        store.put_content(&[new]).unwrap();
    });
    says(app, WikiEvent::Changed(vec![2]));
    settle(app);
}

/// Someone publishes right after they opened the panel. It asks again when a minute is over, once.
#[gpui_kit::test]
fn new_version_while_open(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    let seen = answer(&mut app, Ok((41, 7)), Ok(vec![]));
    let count = || seen.lock().unwrap().len();
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    click_id(&mut app, "page-details");
    settle(&mut app);
    publish(&mut app, 5);
    publish(&mut app, 6);
    assert_eq!(count(), 1);
    let seen = answer(&mut app, Ok((42, 7)), Ok(vec![]));
    let count = || seen.lock().unwrap().len();
    app.wait(Duration::from_secs(61));
    settle(&mut app);
    assert_eq!(count(), 1);
    assert!(has_label(&mut app, "42 views by 7 viewers"));
    app.wait(Duration::from_secs(61));
    settle(&mut app);
    assert_eq!(count(), 1);
}

/// The same while Confluence still has to answer about the version before.
#[gpui_kit::test]
fn new_version_before_the_answer(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    let seen = answer(&mut app, Ok((41, 7)), Ok(vec![]));
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    // The copy gets the version while the question is out, and the screen hears of it first.
    let (shell, mut later) = (app.shell(), content(2, "Long page"));
    later.version = Some(version(5));
    let page = app.cx.read(|cx| shell.read(cx).open_page().unwrap());
    app.window(|window, cx| {
        page.update(cx, |page, cx| {
            page.toggle_details(window, cx);
            page.about.as_mut().unwrap().content = later;
        });
    });
    settle(&mut app);
    assert_eq!(seen.lock().unwrap().len(), 1);
    answer(&mut app, Ok((42, 7)), Ok(vec![]));
    app.wait(Duration::from_secs(61));
    settle(&mut app);
    assert!(has_label(&mut app, "42 views by 7 viewers"));
}

/// "No connection" isn't "no level", and comes back by itself.
#[test]
fn trouble_with_the_level() {
    let said = |level| FromSite {
        views: Err(Asked::NotAllowed),
        versions: Err(Asked::Gone),
        level: Err(level),
    };
    assert!(said(Asked::Offline).trouble().is_some());
    assert!(said(Asked::Gone).trouble().is_none());
}

#[test]
fn weeks_start_on_monday() {
    let day = |text: &str| text.parse::<NaiveDate>().unwrap();
    let all = mondays(day("2026-12-27"));
    assert_eq!(all.len(), WEEKS);
    assert_eq!(all[WEEKS - 1], day("2026-12-21"));
    assert_eq!(all[0], day("2026-11-02"));
    assert_eq!(mondays(day("2026-12-28"))[WEEKS - 1], day("2026-12-28"));
}

/// In a small window it lies over the text, and everything can be reached with the keyboard.
#[gpui_kit::test]
fn panel_at_720(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    answer(&mut app, Ok((41, 7)), Ok(vec![]));
    resize(&mut app, 720., 640.);
    go(&mut app, 2);
    let width =
        |app: &mut TestApp| app.window(|window, _| window.find("page-title").bounds().size.width);
    let before = width(&mut app);
    click_id(&mut app, "page-details");
    settle(&mut app);
    assert_eq!(width(&mut app), before);
    let (panel, page) = app.window(|window, _| {
        (
            window.find("details").bounds(),
            window.find("page").bounds(),
        )
    });
    assert!(panel.left() >= page.left() && panel.right() <= page.right());
    assert!(is_focused(&mut app, |page| page
        .details
        .as_ref()
        .unwrap()
        .focus
        .clone()));
    // Escape gives the keyboard back to the button, and Enter opens it again.
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "details"));
    assert!(is_focused(&mut app, |page| page.details_button.clone()));
    press(&mut app, "enter");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "details"));

    // The rows are one stop, and go on where the button "Show all" was.
    let row = |at: usize| {
        move |page: &PageView| {
            let list = page.details.as_ref().unwrap().list(Which::Here);
            list.rows.focus(at).unwrap().clone()
        }
    };
    let first = on_page(&mut app, |page, _| row(0)(page));
    app.window(|window, cx| first.focus(window, cx));
    settle(&mut app);
    press(&mut app, "end");
    assert!(is_focused(&mut app, row(4)));
    press(&mut app, "tab");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(is_focused(&mut app, row(5)));
    press(&mut app, "home");
    press(&mut app, "down");
    assert!(is_focused(&mut app, row(1)));
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(11));
}

/// A page that this person can't see any more goes from the lists at once, and one that comes in
/// gets there.
#[gpui_kit::test]
fn lists_follow_sync(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    answer(&mut app, Ok((41, 7)), Ok(vec![]));
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    app.wait(Duration::from_secs(1));
    click_id(&mut app, "page-details");
    settle(&mut app);
    let here = |app: &mut TestApp| labels_of(app, "link-here", 9);
    assert_eq!(here(&mut app)[0], "From 10, page");
    assert!(is_on_screen(&mut app, ("related", 10_u64)));
    wiki(&mut app, |store| store.remove(&[10]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![10]));
    settle(&mut app);
    assert_eq!(here(&mut app)[0], "From 11, page");
    // The keyboard stays with its row when another one comes above it.
    let focused = on_page(&mut app, |page, _| {
        let list = page.details.as_ref().unwrap().list(Which::Here);
        list.rows.focus(1).unwrap().clone()
    });
    app.window(|window, cx| focused.focus(window, cx));
    assert!(!is_on_screen(&mut app, ("related", 10_u64)));
    wiki(&mut app, |store| {
        store.put_content(&[content(9, "A new one")]).unwrap();
        store
            .put_text(9, &text("A new one", vec![link(2)], 1))
            .unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![9]));
    app.wait(REST);
    settle(&mut app);
    assert_eq!(
        here(&mut app)[..3],
        ["A new one, page", "From 11, page", "From 12, page"]
    );
    assert!(is_focused(&mut app, |page| {
        let list = page.details.as_ref().unwrap().list(Which::Here);
        list.rows.focus(2).unwrap().clone()
    }));
    // The page itself goes with the keyboard in the panel, and nothing of it stays.
    assert!(with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        let details = page.read(cx).details.as_ref().unwrap();
        details.focus.contains_focused(window, cx) && !details.focus.is_focused(window)
    }));
    wiki(&mut app, |store| store.remove(&[2]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![2]));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "details"));
    assert!(!is_on_screen(&mut app, "related-pages"));
    assert!(with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).focus(cx).is_focused(window)
    }));
}

/// The page goes with the keyboard on a related page.
#[gpui_kit::test]
fn gone_below_the_text(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    app.wait(Duration::from_secs(1));
    settle(&mut app);
    let row = on_page(&mut app, |page, _| page.related.first().unwrap());
    app.window(|window, cx| row.focus(window, cx));
    wiki(&mut app, |store| store.remove(&[2]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![2]));
    settle(&mut app);
    assert!(with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).focus(cx).is_focused(window)
    }));
}

/// Below the text, with why, and gone with the setting.
#[gpui_kit::test]
fn related_pages(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    app.wait(Duration::from_secs(1));
    settle(&mut app);
    assert!(has_label(&mut app, "From 10, page. Links to this page"));
    // The best five.
    let count = on_page(&mut app, |page, _| page.related.count());
    assert_eq!(count, 5);
    with(&mut app, |shell, window, cx| {
        shell.open_settings(window, cx)
    });
    app.wait(Duration::from_secs(1));
    app.click("related-pages-on");
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "related-pages"));
}

/// Each part is a group with a name, and the button says whether it is on.
#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    answer(&mut app, Ok((0, 0)), Ok(vec![]));
    resize(&mut app, 1600., 1200.);
    follow(
        &mut app,
        &format!("{SITE}/wiki/spaces/HR/pages/2"),
        How::Here,
    );
    click_label(&mut app, "Details");
    settle(&mut app);
    for name in [
        "Details of this page",
        "People",
        "Length",
        "Links to this page",
        "Versions",
        "Nobody looked at it in the browser yet.",
        "From 10, page",
    ] {
        assert!(has_label(&mut app, name), "{name}");
    }
    assert!(has_label(&mut app, "Show all 8 links to this page"));
    // What a list lacks is heard too.
    go(&mut app, 10);
    wiki(&mut app, |store| {
        let mut newer = content(11, "From 11");
        newer.version = Some(version(9));
        store.put_content(&[newer]).unwrap();
    });
    click_id(&mut app, "page-details");
    settle(&mut app);
    let gap = "None found yet. Jirst hasn't read the text of every page.";
    assert!(has_label(&mut app, gap));
}

/// Why there is no chart stands in its place.
#[gpui_kit::test]
fn no_weeks(cx: &mut TestAppContext) {
    let mut app = open(cx);
    fill(&mut app);
    answer(&mut app, Ok((41, 7)), Err(Asked::Offline));
    resize(&mut app, 1600., 1200.);
    go(&mut app, 2);
    click_id(&mut app, "page-details");
    settle(&mut app);
    click_id(&mut app, "views-per-week");
    settle(&mut app);
    assert!(has_label(&mut app, "Can't reach Confluence."));
}

/// Work items in the text, and nothing about one that this person can't see.
#[gpui_kit::test]
fn work_you_cant_see(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 900.);
    let card =
        |key: &str| json!({"type": "inlineCard", "attrs": {"url": format!("{SITE}/browse/{key}")}});
    let line = json!({"type": "paragraph", "content": [card("AB-3"), card("SECRET-1")]});
    wiki(&mut app, |store| {
        store
            .put_text(2, &text("Long page", vec![line], 1))
            .unwrap();
    });
    let page = format!("{SITE}/wiki/spaces/HR/pages/2/Long");
    crate::board::tests::store(&mut app, |store| {
        let link = json!({"id": 5, "object": {"url": page, "title": "Page"}});
        store.save_web_links(4, &[link]).unwrap();
    });
    go(&mut app, 2);
    let _seen = answer(&mut app, Ok((1, 1)), Ok(vec![]));
    click_id(&mut app, "page-details");
    settle(&mut app);
    let all = labels_of(&mut app, "jira-work", 5);
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(
        all[0].starts_with("AB-3 Work item 3, x, Unassigned"),
        "{all:?}"
    );
    assert!(all[1].ends_with("Unassigned, links here"), "{all:?}");
    assert!(!all.concat().contains("SECRET"));
}

/// Not knowing isn't the same as having no work items.
#[gpui_kit::test]
fn jira_work_that_cant_be_read(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 1600., 900.);
    wiki(&mut app, |store| {
        store.put_content(&[content(5, "No text yet")]).unwrap();
    });
    go(&mut app, 5);
    click_id(&mut app, "page-details");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "jira-work-note"));
    go(&mut app, 2);
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    click_id(&mut app, "page-details");
    settle(&mut app);
    assert!(has_label(
        &mut app,
        "Jirst couldn't read its copy of Confluence."
    ));
}
