//! The summary, calendar, dependencies and releases of a plan on the screen.

use gpui_kit::SharedString;

use super::*;
use crate::{
    board::tests::DONE,
    space::list::tests::timeline::links::{BLOCKS, RELATES, know_links, link, more},
};

const SQUAD: &str = "customfield_9";

/// The plan with these on top. Story 7 starts after 2, and 9 of epic 8 starts before 7 ends.
fn begin_linked(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut items = more();
    link(&mut items, 100, BLOCKS, 2, 7);
    link(&mut items, 101, BLOCKS, 7, 9);
    link(&mut items, 102, BLOCKS, 3, 9);
    link(&mut items, 103, RELATES, 4, 6);
    // This one isn't on this computer.
    link(&mut items, 104, BLOCKS, 50, 4);
    items[2].fields["description"] = json!({"type": "doc", "version": 1, "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "With scaffolding"}]},
    ]});
    begin_more(cx, spring(), items, know_links)
}

fn begin_more(
    cx: &mut TestAppContext,
    plan: Plan,
    items: Vec<WorkItem>,
    prepare: impl FnOnce(&mut Store) + 'static,
) -> TestApp<'_> {
    let mut app = with_dates(cx, settings("10"), items, move |store| {
        prepare(store);
        store.add_plan(&plan).unwrap();
    });
    connect(&mut app, Fake::default());
    go(&mut app);
    app
}

fn tab(app: &mut TestApp, name: &str) {
    app.click(SharedString::from(format!("tab-{name}")));
    frames(app);
}

fn on(app: &mut TestApp) -> &'static str {
    let plan = plan(app);
    app.cx.read(|cx| plan.read(cx).tab)
}

/// What is chosen on the timeline, and what has a tick.
fn selected(app: &mut TestApp) -> (Option<u64>, Vec<u64>) {
    let plan = plan(app);
    app.cx.read(|cx| {
        let table = plan.read(cx).table.read(cx);
        (table.current(cx), table.selected(cx))
    })
}

/// The work that the timeline was opened for.
fn only(app: &mut TestApp) -> Vec<u64> {
    let plan = plan(app);
    let mut only = app.cx.read(|cx| plan.read(cx).view.narrow.only.clone());
    only.sort_unstable();
    only
}

fn tiles(app: &mut TestApp) -> Vec<u64> {
    let all = (1..=2000).filter(|id: &u64| {
        let id = *id;
        app.peek(|window, _| window.try_find(("tile", id)).is_some())
    });
    all.collect()
}

fn choose(app: &mut TestApp, button: &'static str, line: &str) {
    app.click(button);
    frames(app);
    click_label(app, line);
    press(app, "escape");
    frames(app);
}

#[gpui_kit::test]
fn overview(cx: &mut TestAppContext) {
    let mut app = begin_linked(cx);
    tab(&mut app, "summary");
    // 3 is done, and 1 has 2, 3 and 7 below it. 4, 5 and 6 have no dates.
    for label in [
        "4 without assignee, open work",
        "0 high priority, open work",
        "2 blocked, open work",
        "AB-1 VAT on quotes: 3 to do, 0 in progress, 1 done",
        "AB-7 Check: Late, holds up 1",
    ] {
        let near = label.split([' ', ',']).next().unwrap().to_string();
        assert!(
            !labels(&mut app, label).is_empty(),
            "{label}: {:?}",
            labels(&mut app, &near)
        );
    }
    app.click("blocked");
    frames(&mut app);
    assert_eq!(on(&mut app), TIMELINE);
    assert_eq!(selected(&mut app), (Some(7), Vec::new()));
    assert_eq!(only(&mut app), [7, 9]);
    tab(&mut app, "summary");
    click_label(&mut app, "AB-7 Check: Late, holds up 1");
    frames(&mut app);
    assert_eq!(only(&mut app), [7, 9]);
    app.click("clear-all");
    frames(&mut app);
    assert!(only(&mut app).is_empty());
}

/// The progress of epics by status, and that of teams for one level at a time.
#[gpui_kit::test]
fn progress_of_some(cx: &mut TestAppContext) {
    let mut items = more();
    let team = json!({"id": "t1", "name": "Tigers"});
    for item in &mut items[..2] {
        item.fields[SQUAD] = team.clone();
    }
    let mut app = begin_more(cx, spring(), items, |store| {
        let mut fields = store.references(RefKind::Field).unwrap();
        let kind = "com.atlassian.jira.plugin.system.customfieldtypes:atlassian-team";
        fields.push(field_of(SQUAD, "Squad", kind));
        store.replace_references(RefKind::Field, &fields).unwrap();
    });
    tab(&mut app, "summary");
    let has = |app: &mut TestApp, part: &str| !labels(app, part).is_empty();
    let (doing, to_do) = ("AB-1 VAT on quotes:", "AB-8 House:");
    assert!(has(&mut app, doing) && has(&mut app, to_do));
    choose(&mut app, "top-status", "Doing");
    assert!(has(&mut app, doing) && !has(&mut app, to_do));
    choose(&mut app, "top-status", "Any");
    assert!(has(&mut app, doing) && has(&mut app, to_do));

    // Story 2 counts, and epic 1 only once someone wants epics.
    assert!(has(&mut app, "Tigers: 1 to do, 0 in progress, 0 done"));
    choose(&mut app, "team-level", "Epic");
    assert!(has(&mut app, "Tigers: 0 to do, 1 in progress, 0 done"));
}

/// Rows that are closed open, and a level hides nothing that someone asked for.
#[gpui_kit::test]
fn show_what_is_hidden(cx: &mut TestAppContext) {
    let mut app = begin_linked(cx);
    let plan = plan(&mut app);
    app.window(|window, cx| {
        plan.update(cx, |plan, cx| {
            plan.view.timeline.rows.closed = vec!["1/".into(), "8/".into()];
            plan.view_changed(cx);
            plan.show_on_timeline(&[9], window, cx);
            assert_eq!(plan.view.timeline.rows.closed, ["1/"]);
        });
    });
    frames(&mut app);
    assert_eq!(selected(&mut app), (Some(9), Vec::new()));
    app.window(|window, cx| {
        plan.update(cx, |plan, cx| {
            plan.view.levels = (None, 1);
            plan.view_changed(cx);
            plan.show_on_timeline(&[1, 9, 50], window, cx);
        });
    });
    frames(&mut app);
    assert_eq!(selected(&mut app).0, Some(1));
    let row_of_9 = app.cx.read(|cx| plan.read(cx).row_of(9));
    assert!(row_of_9.is_some());
    assert!(said(&mut app).starts_with("1 of them isn't in this plan"));
}

#[gpui_kit::test]
fn dependencies_page(cx: &mut TestAppContext) {
    let mut app = begin_linked(cx);
    tab(&mut app, "dependencies");
    assert_eq!(tiles(&mut app), [2, 3, 4, 7, 9, 50]);
    assert!(has_label(&mut app, "4 dependencies, 1 late"));
    let late = "AB-7 blocks AB-9, these dates overlap";
    assert_eq!(labels(&mut app, late).len(), 2);
    let away = labels(&mut app, "AB-50 Somewhere else");
    assert!(away[0].contains("Not in the local copy"), "{away:?}");
    let left = |app: &mut TestApp, id: u64| bounds(app, ("tile", id)).left();
    assert!(left(&mut app, 2) < left(&mut app, 7) && left(&mut app, 7) < left(&mut app, 9));

    // Another type of link, and only what fits.
    choose(&mut app, "link-types", "Relates");
    assert_eq!(tiles(&mut app), [2, 3, 4, 6, 7, 9, 50]);
    let plan = plan(&mut app);
    let page = app
        .cx
        .read(|cx| plan.read(cx).pages.dependencies.clone().unwrap());
    let search = app.cx.read(|cx| page.read(cx).search_state());
    app.window(|window, cx| {
        search.update(cx, |it, cx| it.focus(window, cx));
    });
    type_text(&mut app, "scaffold");
    frames(&mut app);
    // Only in the description of 3.
    assert_eq!(tiles(&mut app), [3, 9]);
    press(&mut app, "secondary-a");
    type_text(&mut app, "paint");
    frames(&mut app);
    assert_eq!(tiles(&mut app), [3, 7, 9]);
    type_text(&mut app, "x");
    frames(&mut app);
    assert!(has_label(&mut app, "No dependencies match"));
    app.click("clear-filters");
    frames(&mut app);
    assert_eq!(tiles(&mut app).len(), 7);

    choose(&mut app, "group-tiles", "Parent");
    assert!(has_label(&mut app, "AB-1 VAT on quotes, 3 work items"));
    assert!(has_label(&mut app, "No parent, 3 work items"));

    // From a tile to its card, and to the timeline.
    choose(&mut app, "group-tiles", "None");
    app.window(|window, cx| {
        let focus = page.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    });
    let now = |app: &mut TestApp| app.cx.read(|cx| plan.read(cx).current(cx));
    assert_eq!(now(&mut app), Some(2));
    press(&mut app, "right");
    assert_eq!(now(&mut app), Some(7));
    press(&mut app, "right");
    assert_eq!(now(&mut app), Some(9));
    press(&mut app, "right");
    assert_eq!(now(&mut app), Some(9));
    press(&mut app, "enter");
    frames(&mut app);
    let card = app
        .cx
        .read(|cx| plan.read(cx).card.as_ref().map(|it| it.0.read(cx).item));
    assert_eq!(card, Some(9));
    press(&mut app, "escape");
    frames(&mut app);
    assert!(app.window(|window, cx| page.focus_handle(cx).is_focused(window)));
    menu(&mut app, 9);
    click_label(&mut app, "Show on the timeline");
    frames(&mut app);
    assert_eq!((on(&mut app), selected(&mut app).0), (TIMELINE, Some(9)));
}

/// Links between the stories of two epics are one line, with a list behind its number.
#[gpui_kit::test]
fn lifted_to_epics(cx: &mut TestAppContext) {
    let mut app = begin_linked(cx);
    tab(&mut app, "dependencies");
    choose(&mut app, "tile-level", "Epic");
    assert_eq!(tiles(&mut app), [1, 4, 8, 50]);
    click_label(&mut app, "2 links from AB-1 to AB-8, late");
    frames(&mut app);
    for label in ["Open AB-7 Check", "Open AB-3 Order panels"] {
        assert!(has_label(&mut app, label), "{label}");
    }
    click_label(&mut app, "Open AB-7 Check");
    frames(&mut app);
    let plan = plan(&mut app);
    let card = app
        .cx
        .read(|cx| plan.read(cx).card.as_ref().map(|it| it.0.read(cx).item));
    assert_eq!(card, Some(7));
}

/// Only what is in view is drawn.
#[gpui_kit::test]
fn thousand_tiles(cx: &mut TestAppContext) {
    let items = (100..1100).map(|id| item(id, TO_DO, dates(0, 3, json!({}))));
    let mut items: Vec<WorkItem> = items.collect();
    for id in (100..1100).filter(|id| id % 10 != 9) {
        link(&mut items, id, BLOCKS, id, id + 1);
    }
    let mut app = begin_more(cx, spring(), items, know_links);
    tab(&mut app, "dependencies");
    let count = tiles(&mut app).len();
    assert!((10..120).contains(&count), "{count}");
    let plan = plan(&mut app);
    let page = app
        .cx
        .read(|cx| plan.read(cx).pages.dependencies.clone().unwrap());
    app.window(|window, cx| {
        let focus = page.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    });
    press(&mut app, "end");
    frames(&mut app);
    assert!(is_on_screen(&mut app, ("tile", 1099u64)));
    assert!(!is_on_screen(&mut app, ("tile", 100u64)));
}

#[gpui_kit::test]
fn calendar_of_a_plan(cx: &mut TestAppContext) {
    let today = i64::from(chrono::Datelike::day(&day(0)));
    // Both in the month that shows.
    let (first, second) = (day(10 - today), day(20 - today));
    let mut items = work_of_plan();
    items.push(item(7, TO_DO, json!({"duedate": first.to_string()})));
    let both = json!({START: first.to_string(), "duedate": first.to_string()});
    items.push(item(8, TO_DO, both));
    let mut app = begin_with(cx, spring(), items);
    tab(&mut app, "calendar");
    // Epic 6 has no dates, and 5 is below 2.
    assert!(is_on_screen(&mut app, "item-7"));
    assert!(!is_on_screen(&mut app, "item-6"));
    let from = bounds(&mut app, "item-7").center();
    let to = bounds(&mut app, SharedString::from(format!("day-{second}"))).center();
    app.window(|window, cx| window.drag(from, to, cx));
    frames(&mut app);
    assert_eq!(changed(&mut app), ["7 duedate"]);
    let Change::Field { to, .. } = &steps(&mut app)[0].change else {
        panic!()
    };
    assert_eq!(*to, json!(second.to_string()));
    assert_eq!(edits(&mut app).len(), 0);
    press(&mut app, "secondary-z");
    frames(&mut app);
    assert!(steps(&mut app).is_empty());

    // Two dates are one step to undo.
    let from = bounds(&mut app, "item-8").center();
    let to = bounds(&mut app, SharedString::from(format!("day-{second}"))).center();
    app.window(|window, cx| window.drag(from, to, cx));
    frames(&mut app);
    assert_eq!(steps(&mut app).len(), 2);
    assert!(!labels(&mut app, "Was ").is_empty());
    press(&mut app, "secondary-z");
    frames(&mut app);
    assert!(steps(&mut app).is_empty());

    // Without its date it goes to the list, as a step of the plan.
    remove_date(&mut app, 7);
    assert_eq!(changed(&mut app), ["7 duedate"]);
    assert!(!is_on_screen(&mut app, "item-7"));
    assert_eq!(edits(&mut app).len(), 0);
}

fn remove_date(app: &mut TestApp, item: u64) {
    let id = SharedString::from(format!("item-{item}"));
    app.window(|window, cx| window.right_click(id, cx));
    frames(app);
    click_label(app, "Remove due date");
    frames(app);
}

/// An archived version isn't in the list, but it isn't gone either.
#[gpui_kit::test]
fn archived_in_a_release(cx: &mut TestAppContext) {
    let release = jirst_core::plan::CrossRelease {
        name: "Old".into(),
        versions: vec!["70".into()],
    };
    let mut plan = spring();
    // The second of two that are the same stays when the first goes.
    plan.releases = vec![release.clone(), release];
    let mut app = begin_more(cx, plan, work_of_plan(), |store| {
        let mut old = version("70", Some(3));
        old.json["archived"] = json!(true);
        store.replace_references(RefKind::Version, &[old]).unwrap();
    });
    tab(&mut app, "releases");
    let row = labels(&mut app, "Old, ");
    assert!(row[0].contains("Version 70"), "{row:?}");
    app.window(|window, cx| window.click(("remove-release", 0usize), cx));
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).releases.len(), 1);
}

/// A date that comes from a version can't go here, and the version itself can't move.
#[gpui_kit::test]
fn dates_of_others(cx: &mut TestAppContext) {
    let today = i64::from(chrono::Datelike::day(&day(0)));
    let mut plan = spring();
    plan.dates.versions = true;
    let mut items = work_of_plan();
    let for_version = json!({"fixVersions": [{"id": "70", "name": "Version 70"}]});
    items.push(item(7, TO_DO, for_version));
    let mut app = begin_more(cx, plan, items, move |store| {
        let all = [version("70", Some(12 - today))];
        store.replace_references(RefKind::Version, &all).unwrap();
    });
    tab(&mut app, "calendar");
    remove_date(&mut app, 7);
    assert!(said(&mut app).contains("comes from its version"));
    assert!(steps(&mut app).is_empty() && is_on_screen(&mut app, "item-7"));

    app.click("view-settings");
    app.click("releases");
    app.click("close-side");
    frames(&mut app);
    let to = SharedString::from(format!("day-{}", day(20 - today)));
    let (from, to) = (
        bounds(&mut app, "version-70").center(),
        bounds(&mut app, to).center(),
    );
    app.window(|window, cx| window.drag(from, to, cx));
    frames(&mut app);
    assert!(steps(&mut app).is_empty());
    assert_eq!(edits(&mut app).len(), 0);
    // It would be on its new day while Jira changes it.
    assert_eq!(bounds(&mut app, "version-70").center(), from);
}

fn version(id: &str, by: Option<i64>) -> Reference {
    let mut json = json!({"id": id, "name": format!("Version {id}"), "projectId": 1,
        "released": false, "archived": false, "startDate": day(-3).to_string()});
    if let Some(by) = by {
        json["releaseDate"] = json!(day(by).to_string());
    }
    Reference {
        kind: RefKind::Version,
        id: id.into(),
        name: json["name"].as_str().unwrap().into(),
        json,
    }
}

/// 2 and 4 are for version 70, and 3 is for 71. 2 ends after 70 goes out.
fn begin_released(cx: &mut TestAppContext, plan: Plan) -> TestApp<'_> {
    let mut items = work_of_plan();
    for (at, id) in [(1, "70"), (2, "71"), (3, "70")] {
        items[at].fields["fixVersions"] = json!([{"id": id, "name": format!("Version {id}")}]);
    }
    items[3].fields["status"] = json!({"id": DONE.to_string(), "name": "Done"});
    begin_more(cx, plan, items, |store| {
        let all = [version("70", Some(3)), version("71", Some(30))];
        store.replace_references(RefKind::Version, &all).unwrap();
    })
}

#[gpui_kit::test]
fn releases_page(cx: &mut TestAppContext) {
    let mut app = begin_released(cx, spring());
    tab(&mut app, "releases");
    let rows = labels(&mut app, "Version 70, Alpha");
    assert!(rows[0].contains("Unreleased"), "{rows:?}");
    assert!(
        rows[0].contains("1 to do, 0 in progress, 1 done"),
        "{rows:?}"
    );
    assert!(rows[0].ends_with("1 work item ends later"), "{rows:?}");
    let all = labels(&mut app, "Version 71, Alpha");
    assert!(!all[0].contains("ends later"), "{all:?}");
    let about = app.window(|window, _| {
        let head = window.find("versions-head");
        head.description().unwrap().to_string()
    });
    assert!(about.contains("changes Jira at once"));

    // The dialogs of the releases of a space, that change Jira itself.
    app.click("edit-version-70");
    frames(&mut app);
    assert!(app.window(|window, cx| window.has_active_dialog(cx)));
    press(&mut app, "escape");
    frames(&mut app);
    app.click("create-plan-version");
    frames(&mut app);
    assert!(app.window(|window, cx| window.has_active_dialog(cx)));
    press(&mut app, "escape");
    frames(&mut app);
    assert!(steps(&mut app).is_empty());

    // To the work that is too late.
    click_label(&mut app, "1 work item ends later. Show on the timeline");
    frames(&mut app);
    assert_eq!((on(&mut app), selected(&mut app).0), (TIMELINE, Some(2)));
}

#[gpui_kit::test]
fn several_spaces_together(cx: &mut TestAppContext) {
    let mut app = begin_released(cx, spring());
    tab(&mut app, "releases");
    app.click("create-release");
    frames(&mut app);
    app.click("save-release");
    frames(&mut app);
    assert!(has_label(&mut app, "Fill this in"));
    app.click("release-name");
    type_text(&mut app, "Spring launch");
    for name in ["Version 70", "Version 71"] {
        if name == "Version 70" {
            click_label(&mut app, "Search versions");
        }
        press(&mut app, "secondary-a");
        type_text(&mut app, name);
        press(&mut app, "enter");
        frames(&mut app);
    }
    app.click("save-release");
    frames(&mut app);
    let releases = stored_plan(&mut app).releases;
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].name, "Spring launch");
    assert_eq!(releases[0].versions, ["70", "71"]);
    // From the first start to the last release.
    let row = labels(&mut app, "Spring launch, ");
    let dates = format!(
        "{} to {}",
        crate::releases::date(day(-3)),
        crate::releases::date(day(30))
    );
    assert!(row[0].contains(&dates), "{row:?}");
    let about = app.window(|window, _| {
        let head = window.find("crossed-head");
        head.description().unwrap().to_string()
    });
    assert!(about.contains("stay in this plan"));

    let plan = plan(&mut app);
    let on_top = app.cx.read(|cx| {
        let chart = plan.read(cx).chart.read(cx);
        chart.versions_now()
    });
    assert!(on_top.contains(&("Spring launch".to_string(), day(30))));

    click_label(&mut app, "Remove Spring launch. You can undo this.");
    frames(&mut app);
    assert!(stored_plan(&mut app).releases.is_empty());
    press(&mut app, "secondary-z");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).releases.len(), 1);
    assert_eq!(edits(&mut app).len(), 0);
}

#[gpui_kit::test]
fn leave_a_release_out(cx: &mut TestAppContext) {
    let mut app = begin_released(cx, spring());
    tab(&mut app, "releases");
    app.click("leave-out-70");
    frames(&mut app);
    let has = |app: &mut TestApp, id: u64| {
        let plan = plan(app);
        app.cx
            .read(|cx| plan.read(cx).opened.as_ref().unwrap().items.contains(&id))
    };
    assert!(!has(&mut app, 4) && has(&mut app, 3));
    assert!(labels(&mut app, "Version 70, Alpha")[0].contains("Left out of the plan"));
    app.click("leave-out-71");
    frames(&mut app);
    app.click("leave-out-70");
    frames(&mut app);
    assert!(has(&mut app, 4) && !has(&mut app, 3));
    assert_eq!(stored_plan(&mut app).leave_out.versions, ["71"]);
}

/// The keys for rows do nothing to the board or the timeline that is hidden.
#[gpui_kit::test]
fn keys_on_other_tabs(cx: &mut TestAppContext) {
    let mut app = begin_released(cx, spring());
    click_cell(&mut app, 1, 2, Modifiers::none());
    press(&mut app, "escape");
    tab(&mut app, "releases");
    for key in ["i", "a", "s", "enter", "escape"] {
        press(&mut app, key);
        frames(&mut app);
    }
    assert!(steps(&mut app).is_empty());
    assert_eq!(edits(&mut app).len(), 0);
    assert_eq!(on(&mut app), RELEASES);
}

/// Only the rows in the window are drawn. What is below them stays in it too.
#[gpui_kit::test]
fn thousands_of_releases(cx: &mut TestAppContext) {
    let mut with_release = spring();
    with_release.releases = vec![jirst_core::plan::CrossRelease {
        name: "Together".into(),
        versions: vec!["2".into(), "2999".into()],
    }];
    let mut app = begin_more(cx, with_release, work_of_plan(), |store| {
        let all: Vec<_> = (1..=3000)
            .map(|id| version(&id.to_string(), None))
            .collect();
        store.replace_references(RefKind::Version, &all).unwrap();
    });
    tab(&mut app, "releases");
    let drawn = labels(&mut app, ", Alpha, Unreleased").len();
    assert!((3..100).contains(&drawn), "{drawn}");
    assert!(is_on_screen(&mut app, "version-row-1"));
    let row = labels(&mut app, "Together, ");
    assert!(
        row[0].ends_with("Version 2 (Alpha), Version 2999 (Alpha)"),
        "{row:?}"
    );
    assert!(is_on_screen(&mut app, "create-release"));

    let screen = plan(&mut app);
    app.window(|window, cx| {
        let page = screen.read(cx).pages.releases.clone().unwrap();
        page.read(cx).row_focus.clone().focus(window, cx);
    });
    frames(&mut app);
    press(&mut app, "end");
    frames(&mut app);
    assert!(is_on_screen(&mut app, "version-row-3000"));
    assert!(!is_on_screen(&mut app, "version-row-1"));
    app.click("leave-out-3000");
    frames(&mut app);
    assert_eq!(stored_plan(&mut app).leave_out.versions, ["3000"]);
    assert!(!labels(&mut app, "Version 3000, Alpha, Left out").is_empty());
}

/// The list has to know how high a row is before it draws it.
#[gpui_kit::test]
fn rows_of_releases_fit(cx: &mut TestAppContext) {
    let mut app = begin_released(cx, spring());
    tab(&mut app, "releases");
    for width in [1400., 900., 720.] {
        let size = gpui_kit::size(gpui_kit::px(width), gpui_kit::px(800.));
        app.cx.simulate_window_resize(app.handle, size);
        frames(&mut app);
        for id in ["70", "71"] {
            let row = bounds(&mut app, SharedString::from(format!("version-row-{id}")));
            let cell = bounds(&mut app, SharedString::from(format!("version-cell-{id}")));
            assert!(
                cell.top() >= row.top() && cell.bottom() <= row.bottom(),
                "{width} {id} {row:?} {cell:?}"
            );
        }
    }
}
