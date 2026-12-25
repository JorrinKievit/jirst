use std::time::Duration;

use chrono::{TimeDelta, Utc};
use gpui_kit::{
    Bounds, Pixels, TestAppContext,
    component::ActiveTheme,
    px,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{dashboards::RawGadget, model::RefKind, sync::SyncEvent};
use serde_json::json;

use super::{Choices, layout::LEAST};
use crate::{
    board::tests::{TO_DO, has_label, is_on_screen, item, press, store, type_text},
    dashboards::tests::{frames, from, gadget, go, labels, place, resize, start, titled},
    edit::tests::with,
    screens::Screen,
    testing::TestApp,
};

fn links(id: u64, at: (u64, u64), colour: &str) -> RawGadget {
    let mut it = gadget(id, "quicklinks-gadget", at, None);
    it.json["color"] = json!(colour);
    it
}

/// "Team" has gadget 11, "Mine" 21 and "Of Lee" 31.
fn three(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = start(cx, vec![links(11, (0, 0), "blue")]);
    store(&mut app, |store| {
        for (dashboard, id) in [("2", 21), ("3", 31)] {
            store
                .save_gadgets(dashboard, &[links(id, (0, 0), "blue")])
                .unwrap();
        }
    });
    app
}

fn begin(app: &mut TestApp, ids: &[&str], seconds: u64) {
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    with(app, |shell, window, cx| {
        let choices = Choices {
            seconds,
            ..Choices::load(&shell.copy)
        };
        shell.save_wallboard(&choices, cx);
        shell.start_wallboard(ids, window, cx);
    });
    frames(app);
}

/// Time goes by, as it does for the wallboard: a quarter of a second at a time.
fn pass(app: &mut TestApp, seconds: f32) {
    for _ in 0..(seconds * 4.) as usize {
        app.wait(Duration::from_millis(250));
    }
    frames(app);
}

/// The gadgets on the screen.
fn shown(app: &mut TestApp) -> Vec<u64> {
    let all = [11u64, 12, 13, 14, 21, 31];
    all.into_iter()
        .filter(|id| is_on_screen(app, ("gadget", *id)))
        .collect()
}

fn point_at(app: &mut TestApp, x: f32) {
    app.window(|window, cx| window.pointer_move(gpui_kit::point(px(x), px(300.)), None, cx));
    app.settle();
}

#[gpui_kit::test]
fn view_as_wallboard(cx: &mut TestAppContext) {
    let mut app = three(cx);
    go(&mut app, Screen::Dashboard("1".into()));
    app.click("view-as-wallboard");
    frames(&mut app);
    let is_full = |app: &mut TestApp| app.window(|window, _| window.is_fullscreen());
    assert!(is_full(&mut app));
    assert_eq!(shown(&mut app), [11]);
    for gone in [
        "boards",
        "more-gadget-11",
        "fold-11",
        "view-as-wallboard",
        "close-wallboard",
    ] {
        assert!(!is_on_screen(&mut app, gone), "{gone}");
    }
    // A press on what a gadget shows does nothing.
    app.click("link-Done work items");
    assert_eq!(shown(&mut app), [11]);

    // Where the pointer is at first isn't a move.
    point_at(&mut app, 300.);
    pass(&mut app, 4.);
    assert!(!is_on_screen(&mut app, "close-wallboard"));
    point_at(&mut app, 340.);
    assert!(is_on_screen(&mut app, "close-wallboard"));
    // With one gadget in every place, nothing goes on.
    assert!(!is_on_screen(&mut app, "pause") && !is_on_screen(&mut app, "next"));
    pass(&mut app, 4.);
    assert!(!is_on_screen(&mut app, "close-wallboard"));

    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, "close-wallboard"));
    press(&mut app, "escape");
    frames(&mut app);
    assert!(!is_full(&mut app) && is_on_screen(&mut app, "boards"));

    // From the palette, and closed with the button. The keys of Jirst work again after it.
    press(&mut app, "secondary-k");
    type_text(&mut app, "view as wallboard");
    press(&mut app, "enter");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "wallboard"));
    press(&mut app, "secondary-k");
    app.click("close-wallboard");
    assert!(!is_on_screen(&mut app, "wallboard"));
    press(&mut app, "secondary-k");
    assert!(with(&mut app, |shell, _, _| shell.palette().is_some()));
}

#[gpui_kit::test]
fn its_own_theme(cx: &mut TestAppContext) {
    let mut app = three(cx);
    let is_dark = |app: &mut TestApp| app.window(|_, cx| cx.theme().mode.is_dark());
    let usual = is_dark(&mut app);
    for (id, word) in [
        ("wall-dark", "dark"),
        ("wall-light", "light"),
        ("wall-same", ""),
    ] {
        with(&mut app, |shell, window, cx| {
            shell.open_settings(window, cx)
        });
        app.click(id);
        press(&mut app, "escape");
        assert_eq!(is_dark(&mut app), usual);
        begin(&mut app, &["1"], 30);
        let expected = if word.is_empty() {
            usual
        } else {
            word == "dark"
        };
        assert_eq!(is_dark(&mut app), expected, "{id}");
        // The system goes to light or dark in the evening.
        app.window(crate::theme::Appearance::follow);
        assert_eq!(is_dark(&mut app), expected, "{id}");
        with(&mut app, |shell, window, cx| {
            shell.end_wallboard(window, cx)
        });
        assert_eq!(is_dark(&mut app), usual);
    }
}

fn colours() -> Vec<RawGadget> {
    let mut spacer = gadget(15, "spacer-gadget", (3, 0), None);
    spacer.json["color"] = json!("red");
    vec![
        links(11, (0, 0), "blue"),
        links(12, (1, 0), "blue"),
        links(13, (2, 0), "red"),
        spacer,
        links(14, (4, 0), "red"),
    ]
}

#[gpui_kit::test]
fn same_colour_takes_turns(cx: &mut TestAppContext) {
    let mut app = start(cx, colours());
    begin(&mut app, &["1"], 10);
    assert_eq!(shown(&mut app), [11, 13, 14]);
    pass(&mut app, 11.);
    assert_eq!(shown(&mut app), [12, 13, 14]);
    pass(&mut app, 10.);
    assert_eq!(shown(&mut app), [11, 13, 14]);

    press(&mut app, "x");
    app.click("pause");
    pass(&mut app, 25.);
    assert_eq!(shown(&mut app), [11, 13, 14]);
    assert!(is_on_screen(&mut app, "paused") && !is_on_screen(&mut app, "pause"));
    // "Next" does what it says, also in a pause.
    press(&mut app, "x");
    app.click("next");
    frames(&mut app);
    assert_eq!(shown(&mut app), [12, 13, 14]);
}

#[gpui_kit::test]
fn turns_in_a_slide_show(cx: &mut TestAppContext) {
    let mut app = start(cx, colours());
    store(&mut app, |store| {
        store
            .save_gadgets("2", &[links(21, (0, 0), "blue")])
            .unwrap();
    });
    begin(&mut app, &["1", "2"], 10);
    assert_eq!(shown(&mut app), [11, 13, 14]);
    pass(&mut app, 6.);
    assert_eq!(shown(&mut app), [12, 13, 14]);
    pass(&mut app, 5.);
    assert_eq!(shown(&mut app), [21]);
}

#[gpui_kit::test]
fn spacer(cx: &mut TestAppContext) {
    let mut app = start(cx, colours());
    go(&mut app, Screen::Dashboard("1".into()));
    assert!(!is_on_screen(&mut app, ("gadget", 15u64)));
    // It keeps its room.
    let (above, below) = (place(&mut app, 13), place(&mut app, 14));
    assert!(below.top() - above.bottom() > px(100.));
    begin(&mut app, &["1"], 30);
    let (above, below) = (place(&mut app, 13), place(&mut app, 14));
    assert!(below.top() - above.bottom() > px(100.));
}

#[gpui_kit::test]
fn everything_fits(cx: &mut TestAppContext) {
    let kinds = [
        ("filter-results-gadget", Some(from("project = AB"))),
        ("favourite-filters-gadget", None),
        ("project-gadget", None),
        ("activitystream-gadget", None),
        ("road-map-gadget", None),
        ("issuescalendar-gadget", Some(from("project = AB"))),
        ("quicklinks-gadget", None),
        ("labels-gadget", None),
    ];
    let count = kinds.len() as u64;
    let all = kinds.into_iter().zip(0..).map(|((kind, setup), at)| {
        let mut it = titled(gadget(40 + at, kind, (at / 2, at % 2), setup), kind);
        it.json["color"] = json!(if at / 2 % 2 == 0 { "blue" } else { "red" });
        it
    });
    let mut app = start(cx, all.collect());
    store(&mut app, |store| {
        let many: Vec<_> = (100..150).map(|id| item(id, TO_DO, json!({}))).collect();
        store.save_work_items(&many).unwrap();
    });
    app.sync_says(SyncEvent::WorkItemsChanged {
        keys: (100..150).map(|id| format!("AB-{id}")).collect(),
    });
    for (width, height) in [(1920., 1080.), (1280., 720.), (3840., 2160.)] {
        resize(&mut app, width, height);
        begin(&mut app, &["1"], 30);
        let places: Vec<Bounds<Pixels>> = (40..40 + count).map(|id| place(&mut app, id)).collect();
        for (at, place) in places.iter().enumerate() {
            assert!(
                place.right() <= px(width) && place.bottom() <= px(height),
                "{at} {place:?}"
            );
            assert!(place.size.height > px(80.), "{at} {place:?}");
            let others = places.iter().enumerate().filter(|(other, _)| *other != at);
            assert!(
                others
                    .into_iter()
                    .all(|(_, other)| !place.intersects(other))
            );
        }
        // Whole rows, and then how many more there are.
        let (rows, more) = app.window(|window, _| {
            let gadget = window.within(("gadget", 40u64));
            let more = gadget.find("more");
            assert!(more.bounds().bottom() <= places[0].bottom());
            let label = more.label().unwrap().to_string();
            let rows = (1..150).filter_map(|id| gadget.try_find(format!("item-AB-{id}")));
            let rows: Vec<_> = rows.map(|it| it.bounds()).collect();
            assert!(
                rows.iter()
                    .all(|it| it.bottom() <= more.bounds().top() + px(1.))
            );
            (rows, label)
        });
        assert!(!rows.is_empty());
        assert_eq!(more, format!("{} more", 53 - rows.len()));
        // Also a row with little in it is as wide as the gadget.
        let row = app.window(|window, _| {
            let gadget = window.within(("gadget", 43u64));
            let row = gadget.find(("activity", 0usize)).bounds();
            row.size.width
        });
        assert!(row > places[3].size.width * 0.85, "{row:?}");
        // Rows of 32 pixels have text of 14, and the smallest text is 12.
        assert!(rows[0].size.height >= px(32. * LEAST - 1.));
        // Every day of the calendar shows its number of work items as a whole.
        let today = Utc::now().date_naive();
        app.window(|window, _| {
            let cell = window.find(format!("cell-{today}")).bounds();
            let count = window.find(format!("day-{today}")).bounds();
            assert!(cell.top() <= count.top() && count.bottom() <= cell.bottom());
        });
        with(&mut app, |shell, window, cx| {
            shell.end_wallboard(window, cx)
        });
    }
    const { assert!(12. * LEAST >= 20.) };
}

#[gpui_kit::test]
fn slide_show(cx: &mut TestAppContext) {
    let mut app = three(cx);
    go(&mut app, Screen::Dashboards);
    app.click("slide-show");
    frames(&mut app);
    let is_off = |app: &mut TestApp| {
        app.window(|window, _| window.find("start-slides").disabled() == Some(true))
    };
    assert!(is_off(&mut app));
    let rows = |app: &mut TestApp| labels(app, "show-row-");
    assert_eq!(rows(&mut app), ["Team", "Mine", "Of Lee"]);
    app.click("slide-1");
    app.click("slide-3");
    // Ticking moves nothing, and the arrows do.
    assert_eq!(rows(&mut app), ["Team", "Mine", "Of Lee"]);
    app.click("up-3");
    app.click("up-3");
    assert_eq!(rows(&mut app), ["Of Lee", "Team", "Mine"]);
    app.click("start-slides");
    frames(&mut app);
    let saved = with(&mut app, |shell, _, _| Choices::load(&shell.copy));
    let expected = Choices {
        dashboards: vec!["3".into(), "1".into()],
        ..Choices::default()
    };
    assert_eq!((saved, expected.seconds), (expected.clone(), 30));

    assert_eq!(shown(&mut app), [31]);
    pass(&mut app, 29.);
    assert_eq!(shown(&mut app), [31]);
    pass(&mut app, 2.);
    assert_eq!(shown(&mut app), [11]);
    pass(&mut app, 30.);
    assert_eq!(shown(&mut app), [31]);
    press(&mut app, "x");
    app.click("next");
    frames(&mut app);
    assert_eq!(shown(&mut app), [11]);
}

#[gpui_kit::test]
fn passes_over_what_fails(cx: &mut TestAppContext) {
    let mut app = three(cx);
    store(&mut app, |store| {
        // "Mine" has no gadgets, and "Of Lee" is gone.
        store.save_gadgets("2", &[]).unwrap();
        let all = store.references(RefKind::Dashboard).unwrap();
        let all: Vec<_> = all.into_iter().filter(|it| it.id != "3").collect();
        store.replace_references(RefKind::Dashboard, &all).unwrap();
    });
    begin(&mut app, &["3", "1", "2"], 5);
    // Also when it is the first one, without waiting for its time.
    pass(&mut app, 1.);
    assert_eq!(shown(&mut app), [11]);
    let page = with(&mut app, |shell, _, cx| {
        let it = shell.wallboard.as_ref().unwrap().read(cx);
        it.page.entity_id()
    });
    pass(&mut app, 20.);
    assert_eq!(shown(&mut app), [11]);
    // It stays, and doesn't come in again.
    let now = with(&mut app, |shell, _, cx| {
        let it = shell.wallboard.as_ref().unwrap().read(cx);
        it.page.entity_id()
    });
    assert_eq!(page, now);
}

#[gpui_kit::test]
fn fresh_in_a_pause(cx: &mut TestAppContext) {
    let mut app = three(cx);
    begin(&mut app, &["1", "2"], 10);
    // Sync is busy with the next one already.
    pass(&mut app, 6.);
    press(&mut app, "x");
    app.click("pause");
    pass(&mut app, 301.);
    let asked = with(&mut app, |shell, _, cx| {
        let it = shell.wallboard.as_ref().unwrap().read(cx);
        it.asked["1"]
    });
    assert!(asked > Duration::from_secs(290), "{asked:?}");
}

/// Someone who has only some spaces sees that below a gadget, and it takes room.
#[test]
fn room_for_a_note() {
    use crate::dashboards::gadget::notes_take;
    assert_eq!(notes_take(0), px(0.));
    assert!(notes_take(2) > notes_take(1) && notes_take(1) >= px(35.));
}

#[gpui_kit::test]
fn nothing_to_show(cx: &mut TestAppContext) {
    let mut app = three(cx);
    store(&mut app, |store| {
        for id in ["1", "2"] {
            store.save_gadgets(id, &[]).unwrap();
        }
    });
    begin(&mut app, &["1", "2"], 5);
    pass(&mut app, 1.);
    let next = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            let it = shell.wallboard.as_ref().unwrap().read(cx);
            it.next.as_ref().unwrap().page.entity_id()
        })
    };
    // One round, and not again at every tick.
    let before = next(&mut app);
    pass(&mut app, 2.);
    assert_eq!(next(&mut app), before);
    assert!(has_label(&mut app, "No gadgets on this dashboard yet"));
}

#[test]
fn rounds() {
    let all: Vec<String> = (0..4).map(|it| it.to_string()).collect();
    assert_eq!(super::round(&all, Some("3"), false), all);
    for last in &all {
        let mut round = super::round(&all, Some(last), true);
        assert_ne!(round.first(), Some(last));
        round.sort();
        assert_eq!(round, all);
    }
}

#[gpui_kit::test]
fn reduced_motion(cx: &mut TestAppContext) {
    let mut app = three(cx);
    begin(&mut app, &["1", "2"], 5);
    let moves = |app: &mut TestApp| {
        pass(app, 5.5);
        app.window(|window, _| {
            let all = window.elements();
            let mut parts = all.iter().flat_map(|it| it.path().iter());
            parts.any(|it| it.to_string().starts_with("comes-in"))
        })
    };
    assert!(moves(&mut app));
    app.cx.update(|cx| cx.set_reduce_motion(true));
    assert!(!moves(&mut app));
}

#[gpui_kit::test]
fn stays_awake(cx: &mut TestAppContext) {
    let mut app = three(cx);
    begin(&mut app, &["1"], 30);
    assert_eq!(app.cx.active_idle_sleep_preventions(), 1);
    with(&mut app, |shell, window, cx| {
        shell.end_wallboard(window, cx)
    });
    app.settle();
    assert_eq!(app.cx.active_idle_sleep_preventions(), 0);
}

#[gpui_kit::test]
fn old_numbers(cx: &mut TestAppContext) {
    let mut app = three(cx);
    begin(&mut app, &["1"], 30);
    let says = |app: &mut TestApp, event| {
        app.sync_says(event);
        pass(app, 0.5);
        labels(app, "old-numbers")
            .first()
            .cloned()
            .unwrap_or_default()
    };
    let ago = |minutes| SyncEvent::Synced {
        at: Utc::now() - TimeDelta::minutes(minutes),
    };
    assert_eq!(says(&mut app, SyncEvent::Offline), "");
    assert_eq!(says(&mut app, ago(6)), "");
    let text = says(&mut app, SyncEvent::Offline);
    assert!(text.starts_with("Last synced at ") && text.ends_with("No connection to Jira"));
    // It covers nothing.
    let first = shown(&mut app)[0];
    let above = place(&mut app, first).bottom();
    let top = app.window(|window, _| window.find("old-numbers").bounds().top());
    assert!(above <= top, "{above} {top}");
    let text = says(&mut app, SyncEvent::SignInNeeded);
    assert!(text.ends_with("Sign in again to go on"), "{text}");
    assert_eq!(says(&mut app, ago(0)), "");
}

#[gpui_kit::test]
fn runs_all_night(cx: &mut TestAppContext) {
    let mut app = three(cx);
    begin(&mut app, &["1", "2", "3"], 5);
    let mut pages = Vec::new();
    let before = app.cx.update(|cx| cx.leak_detector_snapshot());
    let wallboard = with(&mut app, |shell, _, _| shell.wallboard.clone().unwrap());
    for _ in 0..2_000 {
        app.window(|window, cx| {
            wallboard.update(cx, |it, cx| it.press_next(window, cx));
            pages.extend(wallboard.read(cx).pages().map(|it| it.downgrade()));
        });
        app.settle();
        app.window(|_, _| {});
        app.settle();
    }
    // Only the one on the screen and the next one are still there.
    let there: std::collections::HashSet<_> = pages
        .iter()
        .filter_map(|it| Some(it.upgrade()?.entity_id()))
        .collect();
    assert_eq!(there.len(), 2);
    let all: std::collections::HashSet<_> = pages.iter().map(|it| it.entity_id()).collect();
    assert!(all.len() > 1_900, "{}", all.len());
    with(&mut app, |shell, window, cx| {
        shell.end_wallboard(window, cx)
    });
    frames(&mut app);
    app.cx.update(|cx| cx.assert_no_new_leaks(&before));
}
