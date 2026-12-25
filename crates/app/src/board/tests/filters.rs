//! The panel "Filter" and the buttons that come from it.

use super::*;
use crate::filter_bar::Setup;
use jirst_core::query::Test;

const NUMBER: &str = "customfield_5";
const SQUAD: &str = "customfield_6";
const NOTE: &str = "customfield_7";

fn fields() -> Vec<Reference> {
    let kit = "com.atlassian.jira.plugin.system.customfieldtypes:";
    let all = [
        ("issuetype", "Work type", ""),
        ("priority", "Priority", ""),
        ("labels", "Labels", ""),
        ("parent", "Parent", ""),
        ("duedate", "Due date", ""),
        ("reporter", "Reporter", ""),
        ("description", "Description", ""),
        ("statusCategory", "Status category", ""),
        (NUMBER, "Weight", "float"),
        (SQUAD, "Squad", "select"),
        (NOTE, "Note", "textfield"),
    ];
    let all = all.map(|(id, name, custom)| {
        let custom = match custom {
            "" => Value::Null,
            custom => json!(format!("{kit}{custom}")),
        };
        Reference {
            kind: RefKind::Field,
            id: id.into(),
            name: name.into(),
            json: json!({"id": id, "name": name, "clauseNames": [id], "schema": {"custom": custom}}),
        }
    });
    all.into()
}

fn squad(id: &str) -> Value {
    json!({SQUAD: {"id": id, "value": format!("Squad {id}")}})
}

/// A board with those fields, and the panel open.
fn open<'a>(cx: &'a mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'a> {
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| store.save_references(&fields()).unwrap());
    news(&mut app, SyncEvent::ReferencesChanged);
    show_filters(&mut app);
    assert!(is_on_screen(&mut app, "filter-panel"));
    app
}

/// In a window with room for all fields, as the tests don't scroll.
fn show_filters(app: &mut TestApp) {
    let tall = size(px(1280.), px(1000.));
    app.cx.simulate_window_resize(app.handle, tall);
    app.click("show-filters");
}

/// Presses something in the row of one field.
fn click_in(app: &mut TestApp, field: &str, id: &'static str) {
    let row = SharedString::from(format!("row-{field}"));
    app.window(|window, cx| window.within(row).click(id, cx));
    app.settle();
}

/// Chooses from the menu "…" of a field.
fn act(app: &mut TestApp, field: &str, action: &str) {
    app.click(format!("arrange-{field}"));
    click_label(app, action);
}

fn add(app: &mut TestApp, name: &str) {
    app.click("add");
    type_text(app, name);
    press(app, "enter");
}

fn setup(app: &mut TestApp) -> Setup {
    store(app, |store| {
        Setup::read(store.setting(Setup::SETTING).unwrap())
    })
}

/// The rows from top to bottom.
fn rows(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window.elements().into_iter().filter_map(|it| {
            let path: Vec<_> = it.path().iter().map(ToString::to_string).collect();
            if !path.iter().any(|id| id == "filter-panel") {
                return None;
            }
            let last = path.last()?;
            Some((it.bounds().top(), last.strip_prefix("row-")?.to_string()))
        });
        let mut all: Vec<_> = all.collect();
        all.sort_by_key(|(top, _)| *top);
        all.into_iter().map(|(_, id)| id).collect()
    })
}

fn days_from_now(days: i64) -> String {
    (Utc::now() + TimeDelta::days(days))
        .date_naive()
        .to_string()
}

#[gpui_kit::test]
fn board_panel(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, squad("1")),
        item(2, TO_DO, squad("2")),
        item(3, DOING, squad("1")),
    ];
    let mut app = open(cx, items);
    let at_first = [
        "assignee",
        "issuetype",
        "status",
        "priority",
        "labels",
        "parent",
        "duedate",
    ];
    assert_eq!(rows(&mut app), at_first);

    // The keyboard goes to the new field at once.
    add(&mut app, "squad");
    assert_eq!(rows(&mut app).last().unwrap(), SQUAD);
    click_in(&mut app, SQUAD, "open");
    assert!(has_label(&mut app, "Squad 1") && has_label(&mut app, "Squad 2"));
    click_label(&mut app, "Squad 1");
    assert_eq!(cards(&mut app), [vec![1], vec![3], vec![]]);
    click_label(&mut app, "Is");
    assert_eq!(cards(&mut app), [vec![1], vec![3], vec![]]);
    click_label(&mut app, "Is not");
    assert_eq!(cards(&mut app), [vec![2], vec![], vec![]]);
    press(&mut app, "escape");
    assert!(has_label(&mut app, "Squad: Not Squad 1"));

    act(&mut app, SQUAD, "Move up");
    let now = rows(&mut app);
    assert_eq!(now[6..], [SQUAD, "duedate"]);
    act(&mut app, SQUAD, "Pin to the bar");
    // What it filters is in the panel, so not twice on the screen.
    assert!(!is_on_screen(&mut app, format!("by-{SQUAD}")));
    app.click("close-filters");
    assert!(!is_on_screen(&mut app, "filter-panel"));
    app.click(format!("by-{SQUAD}"));
    click_label(&mut app, "Squad 1, chosen");
    assert_eq!(cards(&mut app), [vec![1, 2], vec![3], vec![]]);
    press(&mut app, "escape");
    assert!(is_on_screen(&mut app, format!("by-{SQUAD}")));

    // It stays after a restart.
    app.restart();
    assert!(is_on_screen(&mut app, format!("by-{SQUAD}")));
    show_filters(&mut app);
    assert_eq!(rows(&mut app), now);
    act(&mut app, SQUAD, "Remove field");
    assert_eq!(setup(&mut app), Setup::default());

    // One panel at a time.
    app.click("view-settings");
    assert!(!is_on_screen(&mut app, "filter-panel"));
    app.click("show-filters");
    assert!(!is_on_screen(&mut app, "settings-panel"));
}

#[gpui_kit::test]
fn removing_a_field_takes_its_filter(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, squad("1")), item(2, TO_DO, squad("2"))];
    let mut app = open(cx, items);
    add(&mut app, "squad");
    click_in(&mut app, SQUAD, "open");
    click_label(&mut app, "Squad 1");
    press(&mut app, "escape");
    assert_eq!(cards(&mut app)[TO_DO], [1]);
    act(&mut app, SQUAD, "Remove field");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2]);
    assert!(!rows(&mut app).contains(&SQUAD.to_string()));
}

/// The keyboard goes to what comes in the place of what went, and to what someone added.
#[gpui_kit::test]
fn focus_in_the_panel(cx: &mut TestAppContext) {
    let mut app = open(cx, vec![item(1, TO_DO, json!({NUMBER: 7}))]);
    // A row that is only there for its filter stays below the new one.
    app.click("Done work items");
    add(&mut app, "weight");
    assert_eq!(rows(&mut app)[7..], [NUMBER, "statusCategory"]);
    app.click("clear-all");
    // Straight after it is added, someone types.
    add(&mut app, "note");
    type_text(&mut app, "boat");
    assert_eq!(view(&mut app).filters.more[0].field, NOTE);
    app.click(format!("arrange-{NOTE}"));
    press(&mut app, "up");
    press(&mut app, "enter");
    assert!(view(&mut app).filters.more.is_empty());
    // The row above it, because it was the last.
    type_text(&mut app, "8");
    assert_eq!(view(&mut app).filters.more[0].field, NUMBER);
}

#[gpui_kit::test]
fn drag_a_field(cx: &mut TestAppContext) {
    let mut app = open(cx, vec![item(1, TO_DO, json!({}))]);
    let center = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().center())
    };
    for (escape, first) in [(true, "assignee"), (false, "issuetype")] {
        let from = center(&mut app, "grip-assignee");
        let to = center(&mut app, "row-status");
        app.window(|window, cx| {
            window.pointer_down(from, gpui_kit::MouseButton::Left, cx);
            window.pointer_move(
                from + point(px(0.), px(9.)),
                Some(gpui_kit::MouseButton::Left),
                cx,
            );
            window.pointer_move(to, Some(gpui_kit::MouseButton::Left), cx);
        });
        app.settle();
        if escape {
            press(&mut app, "escape");
        }
        app.window(|window, cx| window.pointer_up(to, gpui_kit::MouseButton::Left, cx));
        app.settle();
        assert_eq!(rows(&mut app)[0], first);
    }
    assert_eq!(rows(&mut app)[..3], ["issuetype", "status", "assignee"]);
}

/// The panel scrolls while a field is held at its bottom, also when the pointer rests.
#[gpui_kit::test]
fn drag_past_the_edge(cx: &mut TestAppContext) {
    let mut app = open(cx, vec![item(1, TO_DO, json!({}))]);
    for name in ["weight", "note", "squad", "description", "reporter"] {
        add(&mut app, name);
    }
    // Adding one scrolled to it.
    app.click("close-filters");
    app.click("show-filters");
    let top =
        |app: &mut TestApp| app.window(|window, _| window.find("row-assignee").bounds().top());
    let before = top(&mut app);
    let button = gpui_kit::MouseButton::Left;
    app.window(|window, cx| {
        let from = window.find("grip-assignee").bounds().center();
        let list = window.find("filter-panel").bounds();
        window.pointer_down(from, button, cx);
        window.pointer_move(from + point(px(0.), px(9.)), Some(button), cx);
        let bottom = point(from.x, list.bottom() - px(60.));
        window.pointer_move(bottom, Some(button), cx);
    });
    for _ in 0..100 {
        app.peek(|_, _| {});
    }
    let after = top(&mut app);
    assert!(after < before - px(50.), "{before:?} {after:?}");
}

#[gpui_kit::test]
fn one_state(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, person("a", "Ann")),
        item(2, TO_DO, person("b", "Bo")),
        item(3, TO_DO, json!({})),
    ];
    let mut app = open(cx, items);
    app.click("person-a");
    assert!(has_label(&mut app, "assignee: Ann"));
    click_in(&mut app, "assignee", "open");
    type_text(&mut app, "unas");
    press(&mut app, "enter");
    press(&mut app, "escape");
    assert_eq!(view(&mut app).filters.assignees, [Some("a".into()), None]);
    assert_eq!(cards(&mut app)[TO_DO], [1, 3]);

    // The circles can't say this, so there is a button for it once the panel is closed.
    click_in(&mut app, "assignee", "open");
    click_label(&mut app, "Is not");
    press(&mut app, "escape");
    assert_eq!(cards(&mut app)[TO_DO], [2]);
    assert!(view(&mut app).filters.assignees.is_empty());
    app.click("close-filters");
    assert!(has_label(&mut app, "assignee: Not Ann or Unassigned"));
    app.click("person-b");
    assert!(view(&mut app).filters.more.is_empty());
    assert_eq!(cards(&mut app)[TO_DO], [2]);

    app.click("search-board");
    type_text(&mut app, "work");
    app.click("show-filters");
    // Another filter that is gone starts at "Is" again.
    click_in(&mut app, "assignee", "open");
    click_label(&mut app, "Is not");
    press(&mut app, "escape");
    app.click("clear-all");
    assert!(view(&mut app).filters == Filters::default());
    assert!(has_label(&mut app, "assignee: Any"));
    assert!(!is_on_screen(&mut app, "clear-all"));
    // Nobody comes before the others.
    click_in(&mut app, "assignee", "open");
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(view(&mut app).filters.assignees, [None]);
}

#[gpui_kit::test]
fn quick_choices(cx: &mut TestAppContext) {
    let due = json!({"duedate": Utc::now().date_naive().to_string()});
    let items = vec![
        item(1, TO_DO, person("70121:sam", "Sam")),
        item(2, TO_DO, due),
        item(3, DONE, json!({"duedate": days_from_now(30)})),
    ];
    let mut app = open(cx, items);
    for (name, found) in [
        ("Assigned to me", [vec![1], vec![], vec![]]),
        ("Due this week", [vec![2], vec![], vec![]]),
        ("Done work items", [vec![], vec![], vec![3]]),
    ] {
        app.click(name);
        assert_eq!(cards(&mut app), found, "{name}");
        app.click(name);
        assert!(view(&mut app).filters == Filters::default(), "{name}");
    }
}

#[gpui_kit::test]
fn each_kind(cx: &mut TestAppContext) {
    let items = vec![
        item(
            1,
            TO_DO,
            json!({NUMBER: 3.0, NOTE: "Late boat", "duedate": days_from_now(-3)}),
        ),
        item(
            2,
            TO_DO,
            json!({NUMBER: 8.0, NOTE: "Early boat", "duedate": days_from_now(3)}),
        ),
        item(3, TO_DO, json!({})),
    ];
    let mut app = open(cx, items);

    // Dates.
    let choose = |app: &mut TestApp, field: &str, mode: &str| {
        click_in(app, field, "mode");
        click_label(app, mode);
    };
    for (mode, found) in [
        ("The last", vec![1]),
        ("The next", vec![2]),
        ("Empty", vec![3]),
        ("Not empty", vec![1, 2]),
    ] {
        choose(&mut app, "duedate", mode);
        assert_eq!(cards(&mut app)[TO_DO], found, "{mode}");
    }
    choose(&mut app, "duedate", "The next");
    fill(&mut app, "Due date, how many", "2");
    assert_eq!(cards(&mut app)[TO_DO], [0u64; 0]);
    // While it is empty, the last one stays.
    press(&mut app, "backspace");
    let next = Test::Next {
        amount: 2,
        unit: 'd',
    };
    assert!(view(&mut app).filters.more[0].test == next);
    choose(&mut app, "duedate", "Between");
    assert!(view(&mut app).filters.more.is_empty());
    type_text(&mut app, &days_from_now(0));
    assert_eq!(cards(&mut app)[TO_DO], [2]);
    app.click("clear-all");

    // Numbers.
    add(&mut app, "weight");
    type_text(&mut app, "4");
    assert_eq!(cards(&mut app)[TO_DO], [2]);
    fill(&mut app, "Weight at most", "7");
    assert_eq!(cards(&mut app)[TO_DO], [0u64; 0]);
    fill(&mut app, "Weight at least", "3");
    assert_eq!(cards(&mut app)[TO_DO], [1]);
    app.click("clear-all");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);

    // Words, as they are typed.
    add(&mut app, "note");
    type_text(&mut app, "late");
    assert_eq!(cards(&mut app)[TO_DO], [1]);
    app.click("clear-all");

    // Jira gets one question about a long text, and not one per key.
    let told = watch(&mut app);
    add(&mut app, "description");
    type_text(&mut app, "bo");
    type_text(&mut app, "at");
    assert!(told.borrow().is_empty());
    app.wait(Duration::from_millis(500));
    let asks = told.borrow().last().unwrap().clone().unwrap().asks;
    assert_eq!(asks, ["description ~ \"boat\""]);
}

#[gpui_kit::test]
fn filters_with_the_keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    press(&mut app, "shift-f");
    assert!(is_on_screen(&mut app, "filter-panel"));
    assert!(app.window(|window, _| window.find("Assigned to me").focused()) == Some(true));
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "filter-panel"));
    assert!(app.window(|window, _| window.find("show-filters").focused()) == Some(true));
    // In a field it is a letter.
    app.click("search-board");
    press(&mut app, "shift-f");
    assert!(!is_on_screen(&mut app, "filter-panel"));
}

/// Someone who goes on at once doesn't lose what they typed, and the next board doesn't get it.
#[gpui_kit::test]
fn typed_and_gone(cx: &mut TestAppContext) {
    let mut app = open(cx, vec![item(1, TO_DO, json!({}))]);
    let words = |app: &mut TestApp| match &view(app).filters.more[..] {
        [] => String::new(),
        [one] => match &one.test {
            Test::Contains(words) => words.clone(),
            _ => panic!(),
        },
        _ => panic!(),
    };
    add(&mut app, "description");
    type_text(&mut app, "late");
    app.click("view-settings");
    assert_eq!(words(&mut app), "late");
    app.click("clear-filters");

    app.click("show-filters");
    app.window(|window, cx| {
        window.scroll(
            "filters-list",
            gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-900.))),
            cx,
        )
    });
    click_in(&mut app, "description", "words");
    type_text(&mut app, "boat");
    open_board(&mut app, "20");
    app.wait(Duration::from_millis(600));
    assert_eq!(words(&mut app), "");
    open_board(&mut app, "10");
    assert_eq!(words(&mut app), "boat");
}
