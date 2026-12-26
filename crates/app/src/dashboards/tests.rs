mod edit;
mod numbers;

use std::{sync::Arc, time::Duration};

use chrono::{Days, TimeDelta, Utc};
use gpui_kit::{
    Bounds, Entity, Pixels, TestAppContext, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    dashboards::{Filled, GadgetColour, KINDS, RawGadget, Setup, Text, stored_setup},
    log::{Entry, Logged},
    model::{RefKind, Reference, WorkItem},
    reports::Source,
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::{gadget::colour, page::DashboardPage};
use crate::{
    all_work::tests::{fields, filter},
    board::tests::{
        DOING, DONE, TO_DO, area, boards, changed, has_label, is_on_screen, item, lists, news,
        press, store, type_text,
    },
    edit::tests::{Fake, jira, with},
    screens::Screen,
    testing::TestApp,
    theme::{ActiveRoles, contrast},
};

const ME: &str = "70121:sam";

fn dashboard(id: &str, name: &str, more: Value) -> Reference {
    let mut json = json!({"id": id, "name": name, "description": "",
        "owner": {"accountId": "kim", "displayName": "Kim"},
        "isFavourite": false, "isWritable": false, "systemDashboard": false,
        "self": format!("https://example.atlassian.net/rest/api/3/dashboard/{id}"),
        "view": format!("/jira/dashboards/{id}"), "editPermissions": [],
        "sharePermissions": [{"type": "loggedin"}]});
    json.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    Reference {
        kind: RefKind::Dashboard,
        id: id.into(),
        name: name.into(),
        json,
    }
}

/// A gadget that Jirst knows, in this row and column.
pub(crate) fn gadget(
    id: u64,
    kind: &str,
    (row, column): (u64, u64),
    setup: Option<Setup>,
) -> RawGadget {
    let kind = KINDS.iter().find(|it| it.id == kind).unwrap();
    RawGadget {
        json: json!({"id": id, "moduleKey": format!("{}:{}", kind.plugin, kind.id),
            "color": "blue", "position": {"row": row, "column": column}}),
        ours: setup.map(|setup| stored_setup(&setup, None)),
        jiras: None,
        failed: false,
    }
}

pub(crate) fn titled(mut gadget: RawGadget, title: &str) -> RawGadget {
    gadget.json["title"] = json!(title);
    gadget
}

pub(crate) fn from(jql: &str) -> Setup {
    Setup {
        source: Some(Source::Jql(jql.into())),
        ..Setup::default()
    }
}

fn who(id: &str, name: &str) -> Value {
    json!({"accountId": id, "displayName": name})
}

/// 1 and 2 are open and of this person, 3 is done.
fn three() -> Vec<WorkItem> {
    let ago = |hours: i64| (Utc::now() - TimeDelta::hours(hours)).to_rfc3339();
    let due = Utc::now().date_naive().to_string();
    vec![
        item(
            1,
            TO_DO,
            json!({"assignee": who(ME, "Sam"), "labels": ["roof"], "duedate": due,
                "created": ago(5), "creator": who("kim", "Kim"), "fixVersions": [{"id": "71", "name": "Roof 2.0"}]}),
        ),
        item(
            2,
            DOING,
            json!({"assignee": who(ME, "Sam"), "labels": ["roof", "wall"], "created": ago(6),
                "duedate": due}),
        ),
        item(
            3,
            DONE,
            json!({"created": ago(7), "resolution": {"id": "1", "name": "Done"},
                "fixVersions": [{"id": "71", "name": "Roof 2.0"}]}),
        ),
    ]
}

/// The list has "Team" (1, starred), "Mine" (2) and "Of Lee" (3). "Team" has these gadgets.
pub(crate) fn start(cx: &mut TestAppContext, gadgets: Vec<RawGadget>) -> TestApp<'_> {
    let mut app = TestApp::with_copy(cx, boards(), |store| {
        lists(store);
        fields(store);
        let soon = Utc::now().date_naive() + Days::new(3);
        let version = Reference {
            kind: RefKind::Version,
            id: "71".into(),
            name: "Roof 2.0".into(),
            json: json!({"id": "71", "name": "Roof 2.0", "projectId": 1, "released": false,
                "archived": false, "releaseDate": soon.to_string()}),
        };
        store
            .replace_references(RefKind::Version, &[version])
            .unwrap();
        let filters = [
            filter("100", "Open ones", "resolution = Unresolved", true, true),
            filter("101", "Not starred", "assignee = Ann", false, false),
        ];
        store.replace_references(RefKind::Filter, &filters).unwrap();
        let all = [
            dashboard("1", "Team", json!({"isFavourite": true})),
            dashboard(
                "2",
                "Mine",
                json!({"owner": who(ME, "Sam"), "sharePermissions": []}),
            ),
            dashboard(
                "3",
                "Of Lee",
                json!({"owner": who("lee", "Lee"), "sharePermissions": [
                    {"type": "project", "project": {"id": "1", "name": "Alpha"}},
                    {"type": "group", "group": {"name": "Roofers", "groupId": "g"}}]}),
            ),
        ];
        store.replace_references(RefKind::Dashboard, &all).unwrap();
        store.save_work_items(&three()).unwrap();
        store.save_gadgets("1", &gadgets).unwrap();
    });
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    resize(&mut app, 1400., 900.);
    app
}

pub(crate) fn resize(app: &mut TestApp, width: f32, height: f32) {
    app.cx
        .simulate_window_resize(app.handle, size(px(width), px(height)));
    frames(app);
}

/// Content comes from the background, and is drawn after that.
pub(crate) fn frames(app: &mut TestApp) {
    for _ in 0..4 {
        app.settle();
        app.window(|_, _| {});
    }
}

pub(crate) fn go(app: &mut TestApp, screen: Screen) {
    with(app, |shell, window, cx| shell.go(screen, window, cx));
    frames(app);
}

/// Jira, for everything that asks it.
fn connect(app: &mut TestApp, fake: Fake) -> Arc<Fake> {
    let fake = jira(app, fake);
    let to_ask = fake.clone();
    area(app).update(app.cx, |area, cx| {
        area.set_questions(Some(to_ask));
        cx.notify();
    });
    frames(app);
    fake
}

/// "Team" is open, with these gadgets.
fn open(cx: &mut TestAppContext, gadgets: Vec<RawGadget>) -> TestApp<'_> {
    let mut app = start(cx, gadgets);
    go(&mut app, Screen::Dashboard("1".into()));
    app
}

fn page(app: &mut TestApp) -> Entity<DashboardPage> {
    with(app, |shell, _, _| {
        shell.screens.dashboard_pages().last().unwrap()
    })
}

pub(crate) fn place(app: &mut TestApp, id: u64) -> Bounds<Pixels> {
    app.window(|window, _| window.find(("gadget", id)).bounds())
}

/// How often each gadget was drawn.
fn drawn(app: &mut TestApp, page: &Entity<DashboardPage>) -> Vec<usize> {
    app.cx.read(|cx| {
        let frames = page.read(cx).frames().into_iter();
        frames.map(|it| it.read(cx).drawn).collect()
    })
}

/// What a screen reader hears of the rows whose id starts like this.
pub(crate) fn labels(app: &mut TestApp, start: &str) -> Vec<String> {
    app.window(|window, _| {
        let all = window.elements().into_iter().filter(|it| {
            let last = it.path().last().map(ToString::to_string);
            last.is_some_and(|id| id.starts_with(start))
        });
        all.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

fn here(app: &mut TestApp) -> Screen {
    with(app, |shell, _, _| {
        shell.screens.here.as_ref().unwrap().screen.clone()
    })
}

fn searched(app: &mut TestApp) -> String {
    assert_eq!(here(app), Screen::AllWork);
    with(app, |shell, _, cx| {
        shell
            .screens
            .all_work()
            .unwrap()
            .read(cx)
            .search
            .jql
            .clone()
    })
}

#[gpui_kit::test]
fn list_of_dashboards(cx: &mut TestAppContext) {
    let mut app = start(cx, Vec::new());
    app.click("entry-Dashboards");
    frames(&mut app);
    let team = "Team, owner Kim, for Everyone on example.atlassian.net";
    let mine = "Mine, owner Sam, for Private";
    let lee = "Of Lee, owner Lee, for Alpha, Roofers";
    assert_eq!(labels(&mut app, "dashboard-"), [team, mine, lee]);
    for heading in ["Starred", "Yours", "Shared with you"] {
        assert!(has_label(&mut app, heading), "{heading}");
    }

    // Tab goes through one row, and the arrows to the others, past the headings.
    app.click("search-dashboards");
    for _after in ["slide-show", "create-dashboard", "open-1"] {
        press(&mut app, "tab");
    }
    for (key, id) in [
        ("down", "open-2"),
        ("down", "open-3"),
        ("up", "open-2"),
        ("home", "open-1"),
    ] {
        press(&mut app, key);
        assert!(
            app.window(|window, _| window.find(id).focused() == Some(true)),
            "{id}"
        );
    }

    // It stays under the pointer until the list opens again.
    app.click("star-3");
    assert!(has_label(&mut app, "Remove star: Of Lee"));
    news(&mut app, SyncEvent::ReferencesChanged);
    assert_eq!(labels(&mut app, "dashboard-"), [team, mine, lee]);
    go(&mut app, Screen::AllWork);
    go(&mut app, Screen::Dashboards);
    assert_eq!(labels(&mut app, "dashboard-"), [lee, team, mine]);
    app.click("star-1");
    app.click("star-3");
    go(&mut app, Screen::AllWork);
    go(&mut app, Screen::Dashboards);
    assert!(!has_label(&mut app, "Starred"));

    // A name, an owner, a space and a group.
    for (text, found) in [
        ("tea", team),
        ("LEE", lee),
        ("alpha", lee),
        ("roofers", lee),
    ] {
        app.click("search-dashboards");
        press(&mut app, "secondary-a");
        type_text(&mut app, text);
        assert_eq!(labels(&mut app, "dashboard-"), [found], "{text}");
    }
    type_text(&mut app, "x");
    assert!(labels(&mut app, "dashboard-").is_empty());
    app.click("clear-search");
    assert_eq!(labels(&mut app, "dashboard-").len(), 3);

    // The last one opens again, and from there the entry goes to the list.
    app.click("open-1");
    assert_eq!(here(&mut app), Screen::Dashboard("1".into()));
    go(&mut app, Screen::AllWork);
    app.click("entry-Dashboards");
    assert_eq!(here(&mut app), Screen::Dashboard("1".into()));
    app.click("entry-Dashboards");
    assert_eq!(here(&mut app), Screen::Dashboards);
}

#[gpui_kit::test]
fn not_opened_and_gone(cx: &mut TestAppContext) {
    let mut app = start(cx, Vec::new());
    go(&mut app, Screen::Dashboard("1".into()));
    assert!(has_label(&mut app, "No gadgets on this dashboard yet"));
    connect(&mut app, Fake::default());
    go(&mut app, Screen::Dashboard("2".into()));
    assert!(has_label(&mut app, "Getting this dashboard from Jira"));
    app.sync_says(SyncEvent::Offline);
    frames(&mut app);
    let never = "Jirst hasn't opened this dashboard before";
    assert!(has_label(&mut app, never));

    store(&mut app, |store| {
        let one = [gadget(20, "quicklinks-gadget", (0, 0), None)];
        store.save_gadgets("2", &one).unwrap();
    });
    let news = |id: Option<&str>| SyncEvent::DashboardChanged {
        id: id.map(String::from),
    };
    app.sync_says(news(Some("2")));
    frames(&mut app);
    assert!(is_on_screen(&mut app, ("gadget", 20u64)));

    store(&mut app, |store| {
        store.replace_references(RefKind::Dashboard, &[]).unwrap()
    });
    app.sync_says(news(None));
    frames(&mut app);
    assert!(has_label(&mut app, "This dashboard is gone"));
    app.click("all-dashboards");
    assert_eq!(here(&mut app), Screen::Dashboards);
}

#[gpui_kit::test]
fn same_places(cx: &mut TestAppContext) {
    let links = |id, at| gadget(id, "quicklinks-gadget", at, None);
    let all = vec![links(11, (0, 0)), links(12, (1, 0)), links(13, (0, 1))];
    let mut app = open(cx, all);
    let places = |app: &mut TestApp| [11, 12, 13].map(|id| place(app, id));
    let [first, below, right] = places(&mut app);
    assert_eq!(first.left(), below.left());
    assert!(below.top() >= first.bottom() && right.left() >= first.right());
    assert_eq!(first.top(), right.top());
    assert_eq!(first.size.width, right.size.width);

    // First the row, then the column.
    resize(&mut app, 1000., 2000.);
    let [first, below, right] = places(&mut app);
    assert!(first.left() == right.left() && first.left() == below.left());
    assert!(first.bottom() <= right.top() && right.bottom() <= below.top());
}

#[gpui_kit::test]
fn titles_and_colours(cx: &mut TestAppContext) {
    let own = gadget(12, "quicklinks-gadget", (1, 0), None);
    let mut theirs = titled(own.clone(), "Snelkoppelingen");
    theirs.json["id"] = json!(11);
    let mut app = open(cx, vec![theirs, own]);
    let titles = labels(&mut app, "gadget-title-");
    assert_eq!(titles, ["Snelkoppelingen", "Quick links"]);

    use GadgetColour::*;
    let all = [Blue, Red, Yellow, Green, Cyan, Purple, Gray, White];
    app.cx.read(|cx| {
        let mut seen = all.map(|it| colour(it, cx).1.to_string());
        seen.sort();
        assert!(seen.windows(2).all(|two| two[0] != two[1]));
        // No text is on the colour itself. The theme tests check the colours on this surface.
        assert!(contrast(cx.roles().text, cx.roles().raised) >= 4.5);
    });
}

#[gpui_kit::test]
fn twelve_gadgets(cx: &mut TestAppContext) {
    let table = |id: u64| {
        let setup = from(&format!("issuekey = AB-{}", id % 3 + 1));
        let at = (id / 2, id % 2);
        gadget(id, "filter-results-gadget", at, Some(setup))
    };
    let mut app = start(cx, (0..12).map(table).collect());
    let shell = app.shell();
    app.window(|window, cx| {
        let to = Screen::Dashboard("1".into());
        shell.update(cx, |shell, cx| shell.go(to, window, cx));
    });
    // Before anything in the background is done.
    let first = place(&mut app, 2);
    let is_filled = |app: &mut TestApp| {
        let page = page(app);
        app.cx.read(|cx| {
            let page = page.read(cx);
            page.frames()
                .iter()
                .all(|it| it.read(cx).filled().is_some())
        })
    };
    frames(&mut app);
    assert!(is_filled(&mut app));
    assert_eq!(place(&mut app, 2), first);
    app.wait(Duration::from_secs(1));
    assert_eq!(place(&mut app, 2), first);

    // The ones that are far below aren't drawn, until someone scrolls there.
    let page = page(&mut app);
    let is_drawn = drawn(&mut app, &page).into_iter().map(|it| it > 0);
    let is_drawn: Vec<bool> = is_drawn.collect();
    assert!(is_drawn[0] && is_drawn[5] && !is_drawn[11]);
    page.update(app.cx, |page, cx| page.reveal(11, cx));
    frames(&mut app);
    assert!(drawn(&mut app, &page)[11] > 0);

    // The next time they are as high as they need to be.
    app.restart();
    frames(&mut app);
    go(&mut app, Screen::Dashboard("1".into()));
    let lower = place(&mut app, 0);
    assert!(lower.size.height < first.size.height);
    frames(&mut app);
    assert_eq!(place(&mut app, 0), lower);
}

/// One gadget at both widths, and then at the widest.
fn one<'a>(cx: &'a mut TestAppContext, kind: &str, setup: Option<Setup>) -> TestApp<'a> {
    let mut app = start(cx, vec![gadget(11, kind, (0, 0), setup)]);
    for width in [600., 1160.] {
        resize(&mut app, width, 900.);
        go(&mut app, Screen::Dashboard("1".into()));
        assert!(!is_on_screen(&mut app, ("gadget-says", 11u64)), "{width}");
    }
    resize(&mut app, 2200., 900.);
    app
}

fn panel_shows(app: &mut TestApp) -> Option<u64> {
    let item = with(app, |shell, _, cx| shell.panel.read(cx).item());
    frames(app);
    item
}

#[gpui_kit::test]
fn tables(cx: &mut TestAppContext) {
    let setup = Setup {
        number: Some(1),
        ..Setup::default()
    };
    let mut app = one(cx, "assigned-to-me-gadget", Some(setup));
    let range = |app: &mut TestApp| labels(app, "range");
    assert_eq!(range(&mut app), ["1–1"]);
    assert!(!has_label(&mut app, "Unfold Assigned to me"));
    app.click("next-page");
    frames(&mut app);
    assert_eq!(range(&mut app), ["2–2"]);
    app.click("previous-page");
    frames(&mut app);
    let shown = [1, 2].map(|id| is_on_screen(&mut app, format!("item-AB-{id}")));
    assert_eq!(shown.into_iter().filter(|it| *it).count(), 1);
    let id = if shown[0] { 1 } else { 2 };
    app.click(format!("item-AB-{id}"));
    assert_eq!(panel_shows(&mut app), Some(id));
    app.click("total");
    assert!(searched(&mut app).contains("assignee = currentUser()"));
}

#[gpui_kit::test]
fn filters_and_links(cx: &mut TestAppContext) {
    let mut app = one(cx, "favourite-filters-gadget", None);
    assert!(is_on_screen(&mut app, "starred-100") && !is_on_screen(&mut app, "starred-101"));
    assert!(has_label(&mut app, "2 work items in Open ones"));
    app.click("count-100");
    assert_eq!(searched(&mut app), "resolution = Unresolved");

    store(&mut app, |store| {
        let one = [gadget(12, "quicklinks-gadget", (0, 0), None)];
        store.save_gadgets("1", &one).unwrap();
    });
    let id = Some("1".into());
    app.sync_says(SyncEvent::DashboardChanged { id });
    go(&mut app, Screen::Dashboard("1".into()));
    app.click("link-Done work items");
    assert_eq!(
        searched(&mut app),
        "statusCategory = Done ORDER BY updated DESC"
    );
}

#[gpui_kit::test]
fn spaces(cx: &mut TestAppContext) {
    let mut app = one(cx, "project-gadget", None);
    // Everything is there without room for the name of the lead too.
    resize(&mut app, 700., 900.);
    let gadget = place(&mut app, 11);
    for id in ["space-1", "space-work-1", "space-versions-1"] {
        let at = app.window(|window, _| window.find(id).bounds());
        assert!(
            at.size.width > px(20.) && at.right() <= gadget.right(),
            "{id}"
        );
    }
    resize(&mut app, 2200., 900.);
    app.click("space-work-1");
    assert_eq!(searched(&mut app), "project = AB ORDER BY created DESC");
    go(&mut app, Screen::Dashboard("1".into()));
    app.click("space-versions-1");
    let releases = Screen::Releases {
        space: "1".into(),
        board: Some("10".into()),
        version: None,
    };
    assert_eq!(here(&mut app), releases);
    go(&mut app, Screen::Dashboard("1".into()));
    app.click("space-1");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
}

#[gpui_kit::test]
fn labels_of_a_space(cx: &mut TestAppContext) {
    let setup = Setup {
        spaces: vec!["1".into()],
        ..Setup::default()
    };
    let mut app = one(cx, "labels-gadget", Some(setup));
    let shown = labels(&mut app, "label-");
    assert_eq!(shown, ["roof: 2 work items", "wall: 1 work item"]);
    app.click("label-1");
    let jql = searched(&mut app);
    assert!(jql.contains("project in (AB)") && jql.contains("labels = wall"));
}

#[gpui_kit::test]
fn activity(cx: &mut TestAppContext) {
    let gadgets = vec![gadget(11, "activitystream-gadget", (0, 0), None)];
    let mut app = start(cx, gadgets);
    store(&mut app, |store| {
        let entry = |id, field, to: &str| Entry {
            id,
            at: Utc::now() - TimeDelta::minutes(id as i64),
            by: jirst_core::edits::Person::of(&who("kim", "Kim")).map(Arc::new),
            field,
            from: None,
            to: Some(to.into()),
        };
        let all = vec![
            entry(7, Logged::Resolution, "1"),
            entry(7, Logged::Status, "2"),
            entry(8, Logged::Assignee, "gone"),
        ];
        let updated = store.work_item("AB-2").unwrap().unwrap().updated;
        let names = ["status", "resolution", "assignee"].map(String::from);
        store.save_log(&[(2, updated, all)], &names).unwrap();
    });
    go(&mut app, Screen::Dashboard("1".into()));
    let rows = labels(&mut app, "activity-");
    let news = [
        "Kim changed the status to Done: AB-2 Work item 2",
        "Kim changed the assignee: AB-2 Work item 2",
        "Kim created this: AB-1 Work item 1",
        "Someone created this: AB-2 Work item 2",
    ];
    assert_eq!(rows[..4], news);
    app.click("open-activity-2");
    assert_eq!(panel_shows(&mut app), Some(1));
}

#[gpui_kit::test]
fn road_map(cx: &mut TestAppContext) {
    let mut app = one(cx, "road-map-gadget", None);
    let rows = labels(&mut app, "row-version-");
    assert!(
        rows[0].starts_with("Roof 2.0, ") && rows[0].ends_with(", 1 of 2 resolved"),
        "{rows:?}"
    );
    app.click("work-of-71");
    assert_eq!(searched(&mut app), "fixVersion = 71");
    go(&mut app, Screen::Dashboard("1".into()));
    app.click("version-71");
    let page = Screen::Releases {
        space: "1".into(),
        board: Some("10".into()),
        version: Some("71".into()),
    };
    assert_eq!(here(&mut app), page);
}

#[gpui_kit::test]
fn calendar(cx: &mut TestAppContext) {
    let mut app = one(cx, "issuescalendar-gadget", Some(from("project = AB")));
    let month = |app: &mut TestApp| labels(app, "month")[0].clone();
    let now = Utc::now().date_naive();
    assert_eq!(month(&mut app), now.format("%B %Y").to_string());
    assert!(is_on_screen(&mut app, format!("on-{now}-1")));
    app.click(format!("on-{now}-1"));
    assert_eq!(panel_shows(&mut app), Some(1));

    app.click("next-month");
    frames(&mut app);
    let next = now.checked_add_months(chrono::Months::new(1)).unwrap();
    assert_eq!(month(&mut app), next.format("%B %Y").to_string());
    app.click("this-month");
    frames(&mut app);
    assert_eq!(month(&mut app), now.format("%B %Y").to_string());

    // Without room for names there is a number, for all of that day.
    press(&mut app, "escape");
    resize(&mut app, 460., 900.);
    let page = page(&mut app);
    let size = place(&mut app, 11).size;
    assert!(
        size.width < px(440.),
        "{size:?} {:?}",
        drawn(&mut app, &page)
    );
    app.click(format!("day-{now}"));
    let next = now + Days::new(1);
    let day = format!("duedate >= \"{now}\" AND duedate < \"{next}\"");
    assert_eq!(searched(&mut app), format!("project = AB AND {day}"));
}

#[gpui_kit::test]
fn asks_what_to_show(cx: &mut TestAppContext) {
    let mut unread = gadget(12, "quicklinks-gadget", (1, 0), None);
    unread.failed = true;
    let mut app = open(
        cx,
        vec![gadget(11, "filter-results-gadget", (0, 0), None), unread],
    );
    let title = "Jirst doesn't know what this should show";
    assert_eq!(labels(&mut app, "gadget-says-"), [title, title]);
    app.window(|window, cx| window.click(("gadget-in-browser", 11u64), cx));
    let url = app.cx.opened_url();
    assert_eq!(
        url.as_deref(),
        Some("https://example.atlassian.net/jira/dashboards/1")
    );
}

#[gpui_kit::test]
fn problem_in_one_gadget(cx: &mut TestAppContext) {
    let filter = Setup {
        source: Some(Source::Filter("999".into())),
        ..Setup::default()
    };
    let mut add_on = titled(gadget(13, "quicklinks-gadget", (1, 0), None), "Time sheets");
    add_on.json["moduleKey"] = json!("com.example:sheet");
    let gadgets = vec![
        gadget(11, "filter-results-gadget", (0, 0), Some(filter)),
        gadget(12, "voted-gadget", (0, 1), None),
        // The same question.
        gadget(16, "voted-gadget", (3, 1), None),
        add_on,
        gadget(14, "quicklinks-gadget", (1, 1), None),
        gadget(
            15,
            "pie-chart-gadget",
            (2, 0),
            Some(Setup {
                field: Some("labels".into()),
                ..from("project = AB")
            }),
        ),
    ];
    let mut app = open(cx, gadgets);
    let says = |app: &mut TestApp, second: &str| {
        let all = [
            "This filter isn't shared with you",
            second,
            "Time sheets only works in Jira",
            second,
        ];
        assert_eq!(labels(app, "gadget-says-"), all);
    };
    says(&mut app, "Waiting for a connection");
    // The others don't notice.
    assert!(is_on_screen(&mut app, "link-Done work items"));

    connect(&mut app, Fake::default());
    says(&mut app, "Jira is answering this");
    app.sync_says(SyncEvent::Offline);
    frames(&mut app);
    says(&mut app, "Waiting for a connection");

    // Jira answers, once.
    let fake = Fake::default();
    let answers = [Ok((vec![1, 77], None)), Ok((vec![78], None))];
    fake.pages.lock().unwrap().extend(answers);
    let fake = connect(&mut app, fake);
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    frames(&mut app);
    frames(&mut app);
    assert_eq!(labels(&mut app, "gadget-says-").len(), 2);
    for id in [12u64, 16] {
        let is_there = app.window(|window, _| {
            let gadget = window.within(("gadget", id));
            gadget.try_find("item-AB-1").is_some()
        });
        assert!(is_there, "{id}");
    }
    assert!(has_label(&mut app, "1 work item isn't copied yet"));
    news(&mut app, changed(&[1]));
    frames(&mut app);
    assert_eq!(fake.asked.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn refused(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![gadget(11, "voted-gadget", (0, 0), None)]);
    let fake = Fake::default();
    let no = jirst_core::api::ApiError::Refused {
        status: 400,
        messages: vec!["No voting here".into()],
    };
    fake.pages.lock().unwrap().push_back(Err(no));
    connect(&mut app, fake);
    go(&mut app, Screen::Dashboard("1".into()));
    frames(&mut app);
    let title = "Jira doesn't accept this query";
    assert_eq!(labels(&mut app, "gadget-says-"), [title]);
}

#[gpui_kit::test]
fn introduction(cx: &mut TestAppContext) {
    let html = "<h2>Welcome</h2><script>alert(1)</script><style>p{}</style>
        <ul><li>One</li></ul><p><b>Bold</b> <a href=\"https://example.com/x\">a link</a></p>
        <img src=\"https://example.com/p.png\"><iframe src=\"https://example.com\"></iframe>";
    let setup = |html: &str| Setup {
        text: Some(Text::Html(html.into())),
        ..Setup::default()
    };
    let kind = "introduction-dashboard-item";
    let mut app = open(cx, vec![gadget(11, kind, (0, 0), Some(setup(html)))]);
    let page = page(&mut app);
    let document = app.cx.read(|cx| {
        let frames = page.read(cx).frames();
        match frames[0].read(cx).filled() {
            Some(Filled::Text { document, .. }) => document.to_string(),
            _ => panic!("no text"),
        }
    });
    for there in [
        "\"heading\"",
        "\"bulletList\"",
        "\"strong\"",
        "example.com/x",
    ] {
        assert!(document.contains(there), "{there}");
    }
    for gone in ["alert", "p{}", "p.png", "iframe"] {
        assert!(!document.contains(gone), "{gone}");
    }
    app.click("show-in-jira");
    let url = app.cx.opened_url().unwrap();
    assert!(url.ends_with("/jira/dashboards/1"));

    store(&mut app, |store| {
        let one = [gadget(11, kind, (0, 0), Some(setup("<p>Only text</p>")))];
        store.save_gadgets("1", &one).unwrap();
    });
    let id = Some("1".into());
    app.sync_says(SyncEvent::DashboardChanged { id });
    frames(&mut app);
    assert!(!is_on_screen(&mut app, "show-in-jira"));
}

#[gpui_kit::test]
fn follows_changes(cx: &mut TestAppContext) {
    let gadgets = vec![
        gadget(11, "favourite-filters-gadget", (0, 0), None),
        gadget(
            12,
            "filter-results-gadget",
            (0, 1),
            Some(from("issuekey = AB-1")),
        ),
    ];
    let mut app = open(cx, gadgets);
    assert!(has_label(&mut app, "2 work items in Open ones"));
    let page = page(&mut app);
    let before = drawn(&mut app, &page);
    let mut done = three().remove(1);
    done.fields["resolution"] = json!({"id": "1", "name": "Done"});
    done.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[done]).unwrap());
    app.sync_says(changed(&[2]));
    app.wait(Duration::from_millis(900));
    app.peek(|_, _| {});
    app.settle();
    let after = drawn(&mut app, &page);
    frames(&mut app);
    assert!(has_label(&mut app, "1 work item in Open ones"));
    assert!(after[0] > before[0]);
    assert_eq!(after[1], before[1]);
}

#[gpui_kit::test]
fn minimise(cx: &mut TestAppContext) {
    let links = |id, row| gadget(id, "quicklinks-gadget", (row, 0), None);
    let mut app = open(cx, vec![links(11, 0), links(12, 1)]);
    let (first, second) = (place(&mut app, 11), place(&mut app, 12));
    let fold = |app: &mut TestApp| app.window(|window, cx| window.click(("fold", 11u64), cx));
    fold(&mut app);
    frames(&mut app);
    let is_folded = |app: &mut TestApp| {
        assert_eq!(place(app, 11).size.height, super::gadget::HEAD);
        assert!(place(app, 12).top() < second.top());
    };
    is_folded(&mut app);
    app.restart();
    resize(&mut app, 1400., 900.);
    go(&mut app, Screen::Dashboard("1".into()));
    is_folded(&mut app);
    fold(&mut app);
    frames(&mut app);
    assert!(place(&mut app, 11).size.height > first.size.height / 3.);
    assert!(app.window(|window, _| {
        let gadget = window.within(("gadget", 11u64));
        gadget.try_find("link-Done work items").is_some()
    }));
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let filters = |id, at| gadget(id, "favourite-filters-gadget", at, None);
    let mut app = open(
        cx,
        vec![
            filters(11, (0, 0)),
            filters(12, (1, 0)),
            filters(13, (0, 1)),
        ],
    );
    // Which gadget has the focus, after each Tab.
    let mut seen = Vec::new();
    while seen.last() != Some(&12) {
        assert!(seen.len() < 40);
        press(&mut app, "tab");
        let page = page(&mut app);
        let id = app.window(|window, cx| {
            let frames = page.read(cx).frames();
            let mut frames = frames.iter().map(|it| it.read(cx));
            let inside = frames.find(|it| it.focus.contains_focused(window, cx));
            inside.map(|it| it.gadget.id)
        });
        seen.push(id.unwrap_or(0));
    }
    let count = |id| seen.iter().filter(|it| **it == id).count();
    // Two in the title, the name of a filter and its number.
    assert!(count(11) >= 4, "{seen:?}");
    seen.retain(|id| *id > 0);
    seen.dedup();
    assert_eq!(seen, [11, 13, 12]);
}

/// More filters than a gadget has room for.
fn many_filters(cx: &mut TestAppContext, count: u64) -> TestApp<'_> {
    let kind = "favourite-filters-gadget";
    let all = vec![
        gadget(11, kind, (0, 0), None),
        gadget(12, kind, (1, 0), None),
    ];
    let mut app = start(cx, all);
    store(&mut app, |store| {
        let all: Vec<_> = (100..100 + count)
            .map(|id| {
                filter(
                    &id.to_string(),
                    &format!("F{id}"),
                    "issuekey = AB-1",
                    true,
                    true,
                )
            })
            .collect();
        store.replace_references(RefKind::Filter, &all).unwrap();
    });
    news(&mut app, SyncEvent::ReferencesChanged);
    go(&mut app, Screen::Dashboard("1".into()));
    app
}

#[gpui_kit::test]
fn keyboard_stays_in_view(cx: &mut TestAppContext) {
    let mut app = many_filters(cx, 14);
    // One below the other, and both higher than the window.
    resize(&mut app, 700., 320.);
    app.window(|window, cx| window.click(("fold", 11u64), cx));
    app.window(|window, cx| window.click(("fold", 11u64), cx));
    frames(&mut app);
    let mut seen = [0, 0];
    // Into the second gadget, and back into the first.
    for step in 0..56 {
        press(&mut app, if step < 44 { "tab" } else { "shift-tab" });
        frames(&mut app);
        app.window(|window, _| {
            let page = window.find("dashboard").bounds();
            for (id, seen) in [11u64, 12].into_iter().zip(&mut seen) {
                let all = window.within(("gadget", id)).elements().into_iter();
                let mut all = all.filter(|it| it.focused() == Some(true));
                let Some(at) = all.next_back().map(|it| it.bounds()) else {
                    continue;
                };
                *seen += 1;
                // The part that scrolls, and the button in it.
                let view = window.within(("gadget", id)).find("content").bounds();
                let is_in = at.bottom() <= view.bottom() && at.bottom() <= page.bottom();
                assert!(
                    is_in && at.top() >= page.top(),
                    "{id}, step {step}: {at:?} in {view:?} in {page:?}"
                );
            }
        });
    }
    assert!(seen[0] > 30 && seen[1] > 2, "{seen:?}");
}

#[gpui_kit::test]
fn wheel(cx: &mut TestAppContext) {
    let mut app = many_filters(cx, 30);
    // Low enough for the dashboard to scroll too.
    resize(&mut app, 1000., 400.);
    // The sidebar has the starred filters too.
    let top = |app: &mut TestApp| {
        app.window(|window, _| {
            let gadget = window.within(("gadget", 11u64));
            gadget.find("starred-100").bounds().top()
        })
    };
    let (gadget, row) = (place(&mut app, 11), top(&mut app));
    let turn = |app: &mut TestApp, by: f32| {
        let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(by)));
        app.window(|window, cx| window.scroll(("gadget", 11u64), delta, cx));
        frames(app);
    };
    turn(&mut app, -100.);
    assert_eq!(place(&mut app, 11), gadget);
    assert_eq!(top(&mut app), row - px(100.));
    // At its end the dashboard goes on.
    turn(&mut app, -5000.);
    assert_eq!(place(&mut app, 11), gadget);
    turn(&mut app, -50.);
    assert_eq!(place(&mut app, 11).top(), gadget.top() - px(50.));
}

#[gpui_kit::test]
fn panel_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let mut app = open(cx, vec![gadget(11, "activitystream-gadget", (0, 0), None)]);
    let is_there = |app: &mut TestApp| {
        app.window(|window, _| window.find("open-activity-0").focused() == Some(true))
    };
    for _ in 0..20 {
        press(&mut app, "tab");
        if is_there(&mut app) {
            break;
        }
    }
    press(&mut app, "enter");
    assert_eq!(panel_shows(&mut app), Some(1));
    with(&mut app, |shell, window, cx| shell.close_panel(window, cx));
    frames(&mut app);
    assert!(is_there(&mut app));
}

#[gpui_kit::test]
fn asks_each_query_once(cx: &mut TestAppContext) {
    let mut app = start(
        cx,
        vec![gadget(11, "favourite-filters-gadget", (0, 0), None)],
    );
    // More than the store keeps answers for.
    store(&mut app, |store| {
        let all: Vec<_> = (100..160)
            .map(|id| {
                let jql = format!("issue in linkedIssues(AB-{id}, x{id})");
                filter(&id.to_string(), &format!("F{id}"), &jql, true, true)
            })
            .collect();
        store.replace_references(RefKind::Filter, &all).unwrap();
    });
    let fake = Fake::default();
    let answers = (0..500).map(|_| Ok((vec![1], None)));
    fake.pages.lock().unwrap().extend(answers);
    let fake = connect(&mut app, fake);
    news(&mut app, SyncEvent::ReferencesChanged);
    go(&mut app, Screen::Dashboard("1".into()));
    frames(&mut app);
    app.wait(Duration::from_secs(130));
    frames(&mut app);
    assert_eq!(fake.asked.lock().unwrap().len(), 60);
}

/// Someone who changes what a gadget shows sees all of it, also the line about who answered.
#[gpui_kit::test]
fn height_after_a_new_setup(cx: &mut TestAppContext) {
    let first = from("project = AB");
    let gadgets = vec![gadget(11, "filter-results-gadget", (0, 0), Some(first))];
    let mut app = open(cx, gadgets);
    let fake = Fake::default();
    let answer = Ok((vec![1], None));
    fake.pages.lock().unwrap().push_back(answer);
    connect(&mut app, fake);
    let page = page(&mut app);
    let to = Setup {
        number: Some(1),
        ..from("issue in votedIssues()")
    };
    app.window(|window, cx| {
        page.update(cx, |page, cx| page.keep_mine(11, Some(&to), window, cx));
    });
    for _ in 0..3 {
        frames(&mut app);
    }
    assert!(has_label(&mut app, "Jira answered this just now"));
    let (height, wanted) = app.cx.read(|cx| {
        let frame = page.read(cx).frame(11, cx).unwrap();
        let frame = frame.read(cx);
        (frame.height, frame.wanted().unwrap())
    });
    assert!((height - wanted).abs() <= px(1.), "{height} {wanted}");
    assert_eq!(place(&mut app, 11).size.height, height);
}
