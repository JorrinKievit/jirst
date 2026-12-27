use gpui_kit::{Entity, TestAppContext, test::TestWindowExt};
use jirst_core::model::Reference;
use serde_json::json;

use super::*;
use crate::{
    board::tests::{has_label, is_on_screen, press, settings, start, type_text},
    screens::Screen,
    shell::Row,
    testing::{TestApp, board, space},
};

fn part(name: &str, is_shown: bool) -> Part {
    (name.into(), is_shown)
}

#[test]
fn arranged_parts() {
    let all = ["A", "B", "C"];
    let default = [part("A", true), part("B", true), part("C", true)];
    assert_eq!(arrange(Vec::new(), &all), default);
    // One is gone, one is there twice, and one is new.
    let stored = vec![
        part("C", true),
        part("Old", true),
        part("A", false),
        part("C", false),
    ];
    let expected = [part("C", true), part("A", false), part("B", true)];
    assert_eq!(arrange(stored, &all), expected);
    // A new first one has none to follow.
    let expected = [part("A", true), part("C", true), part("B", true)];
    assert_eq!(
        arrange(vec![part("C", true), part("B", true)], &all),
        expected
    );
}

fn site() -> Vec<Reference> {
    vec![
        space("1", "AB", "Alpha"),
        space("2", "CD", "Beta"),
        board("10", "Alpha board", Some(1), "software"),
        board("20", "Beta board", Some(2), "software"),
        board("30", "Someone's board", None, "software"),
    ]
}

/// Every row, as text.
fn rows(app: &mut TestApp) -> Vec<String> {
    let shell: Entity<Shell> = app.shell();
    app.cx.read(|cx| {
        let shell = shell.read(cx);
        let text = |row: &Row| match row {
            Row::Entry(at) => shell.screens.entries()[*at].name.into(),
            Row::Filter(at) => shell.filters[*at].name.clone(),
            Row::Dashboard(at) => shell.starred_dashboards[*at].1.to_string(),
            Row::Gap => "-".into(),
            Row::Section(name) => name.to_uppercase(),
            Row::Space { name, .. } => name.to_string(),
            Row::Board { index, .. } => shell.boards[*index].name.to_string(),
        };
        shell.rows().iter().map(text).collect()
    })
}

/// Without the screens above them.
fn spaces(app: &mut TestApp) -> Vec<String> {
    let mut rows = rows(app);
    let at = rows.iter().position(|it| it == "SPACES").unwrap();
    rows.split_off(at + 1)
}

#[gpui_kit::test]
fn spaces_fold(cx: &mut TestAppContext) {
    let mut app = TestApp::signed_in(cx, site());
    app.click("hide-boards-1");
    let expected = [
        "Alpha",
        "Beta",
        "Beta board",
        "Other boards",
        "Someone's board",
    ];
    for _ in 0..2 {
        assert_eq!(spaces(&mut app), expected);
        app.restart();
    }
    // The name opens the space, and its row says where someone is while the board has none.
    app.click("sidebar-space-1");
    let shell = app.shell();
    app.cx
        .read(|cx| assert_eq!(shell.read(cx).current_board(), Some("10")));
    let is_open = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).selected() == Some(true))
    };
    assert!(is_open(&mut app, "row-space-1"));

    // With the keys, and Left on a board goes to its space first.
    press(&mut app, "right");
    assert_eq!(spaces(&mut app)[..2], ["Alpha", "Alpha board"]);
    assert!(!is_open(&mut app, "row-space-1"));
    press(&mut app, "down");
    press(&mut app, "left");
    assert_eq!(spaces(&mut app)[..2], ["Alpha", "Alpha board"]);
    press(&mut app, "left");
    assert_eq!(spaces(&mut app)[..2], ["Alpha", "Beta"]);
    // There is nothing to open.
    app.click("sidebar-space-");
    assert_eq!(spaces(&mut app).last().unwrap(), "Other boards");
    assert!(!is_open(&mut app, "row-space-"));
    app.window(|window, cx| shell.update(cx, |it, cx| it.open_board("30", window, cx)));
    app.wait(std::time::Duration::from_secs(1));
    assert!(is_open(&mut app, "row-space-") && !is_open(&mut app, "row-space-1"));
}

#[gpui_kit::test]
fn starred_first(cx: &mut TestAppContext) {
    let dashboard = |id: &str, name: &str, is_starred: bool| Reference {
        kind: RefKind::Dashboard,
        id: id.into(),
        name: name.into(),
        json: json!({"id": id, "name": name, "isFavourite": is_starred}),
    };
    let mut app = TestApp::with_copy(cx, site(), |store| {
        let all = [dashboard("7", "Team", true), dashboard("8", "Sales", false)];
        store.replace_references(RefKind::Dashboard, &all).unwrap();
    });
    let expected = [
        "For you",
        "All work",
        "Filters",
        "Dashboards",
        "Team",
        "Plans",
    ];
    assert_eq!(rows(&mut app)[..6], expected);
    app.click("sidebar-dashboard-7");
    let shell = app.shell();
    let here = app.cx.read(|cx| shell.read(cx).screens.here.clone());
    assert_eq!(here.unwrap().screen, Screen::Dashboard("7".into()));
    app.window(|window, _| {
        assert_eq!(window.find("row-dashboards-7").selected(), Some(true));
        assert_eq!(window.find("row-entry-Dashboards").selected(), Some(false));
    });
    // The page and the sidebar show the same star.
    app.click("star-dashboard");
    assert!(!rows(&mut app).contains(&"Team".into()));
    app.click("star-dashboard");
    assert!(rows(&mut app).contains(&"Team".into()));
    app.click("star-dashboard-7");
    assert!(!rows(&mut app).contains(&"Team".into()));
    assert!(has_label(&mut app, "Star this dashboard: Team"));

    app.click("star-space-2");
    for _ in 0..2 {
        assert_eq!(spaces(&mut app)[..3], ["Beta", "Beta board", "Alpha"]);
        app.restart();
    }
    app.click("sidebar-space-2");
    press(&mut app, "s");
    assert_eq!(spaces(&mut app)[0], "Alpha");
}

#[gpui_kit::test]
fn customize(cx: &mut TestAppContext) {
    let mut app = TestApp::signed_in(cx, site());
    press(&mut app, "secondary-k");
    type_text(&mut app, "customize");
    press(&mut app, "enter");
    let wait = std::time::Duration::from_secs(1);
    app.wait(wait);
    assert!(is_on_screen(&mut app, "parts") && !is_on_screen(&mut app, "reset-sidebar"));
    app.click("show-Plans");
    app.click("up-All work");
    // Already the first one.
    app.click("up-All work");
    // Below the spaces it gets some room.
    for _ in 0..3 {
        app.click("down-Dashboards");
    }
    app.click("down-Dashboards");
    press(&mut app, "escape");
    app.wait(wait);
    let expected = [
        "All work",
        "For you",
        "Filters",
        "SPACES",
        "Alpha",
        "Alpha board",
        "Beta",
        "Beta board",
        "Other boards",
        "Someone's board",
        "-",
        "Dashboards",
    ];
    for _ in 0..2 {
        assert_eq!(rows(&mut app), expected);
        app.restart();
    }
    // Search still finds it.
    press(&mut app, "secondary-k");
    type_text(&mut app, "go to plans");
    assert!(has_label(&mut app, "Go to Plans"));
    press(&mut app, "escape");
    press(&mut app, "escape");

    let shell = app.shell();
    app.window(|window, cx| shell.update(cx, |it, cx| it.customize_sidebar(window, cx)));
    app.wait(wait);
    app.click("reset-sidebar");
    assert_eq!(rows(&mut app)[..2], ["For you", "All work"]);
    assert!(!is_on_screen(&mut app, "reset-sidebar"));
    // The keyboard is still in the dialog.
    press(&mut app, "tab");
    press(&mut app, "space");
    assert_eq!(rows(&mut app)[0], "All work");
}

#[gpui_kit::test]
fn keys_of_the_tabs(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), Vec::new());
    let shell = app.shell();
    let here = |app: &mut TestApp| {
        let here = app.cx.read(|cx| shell.read(cx).screens.here.clone());
        here.unwrap().screen
    };
    press(&mut app, "3");
    assert!(matches!(here(&mut app), Screen::Reports { .. }));
    press(&mut app, "7");
    assert!(matches!(here(&mut app), Screen::SpaceList { .. }));
    press(&mut app, "2");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    // Where someone types, it is a digit.
    press(&mut app, "secondary-k");
    type_text(&mut app, "3");
    press(&mut app, "escape");
    press(&mut app, "escape");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
}
