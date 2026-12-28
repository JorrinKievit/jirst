//! A database on the screen, from the copy that Confluence left.

use chrono::Utc;
use gpui_kit::{
    Entity, TestAppContext,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::wiki::{
    Asked, Content, Kind as Of, WikiEvent,
    databases::{
        CardSize, Filter, Layout, On, Rule, Sort, SumKind, Tag, Test, Value, View, Wanted,
    },
    edits::{Why, WikiEdit, WikiState},
};
use serde_json::{Value as Json, json};

use super::{DatabaseView, Panel, Section};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
    wiki::{
        links::How,
        page_tests::{
            SITE, click_id, content, count, follow, go, line, on_page, open, resize, says, settle,
            text, wiki, with,
        },
        screens::WikiScreen,
        tests::here,
    },
};

const DATABASE: u64 = 90;

fn fields() -> Vec<Json> {
    let options = json!([{"id": "o1", "label": "Open"}, {"id": "o2", "label": "Closed"}]);
    vec![
        json!({"id": "name", "name": "Name", "type": "text"}),
        json!({"id": "price", "name": "Price", "type": "number"}),
        json!({"id": "state", "name": "State", "type": "select", "settings": {"options": options}}),
        json!({"id": "day", "name": "Day", "type": "date"}),
        json!({"id": "done", "name": "Done", "type": "checkbox"}),
        json!({"id": "who", "name": "Who", "type": "user"}),
    ]
}

fn entry(id: &str, name: &str, price: f64, state: &str, day: &str) -> Json {
    let label = if state == "o1" { "Open" } else { "Closed" };
    json!({"id": id, "values": {
        "name": {"type": "text", "plain": name},
        "price": {"type": "number", "value": price.to_string()},
        "state": {"type": "select", "value": [{"id": state, "label": label}]},
        "day": {"type": "date", "value": day},
        "done": {"type": "checkbox", "value": false},
        "who": {"type": "user", "value": [{"accountId": "sam"}]},
    }})
}

fn three() -> Vec<Json> {
    vec![
        entry("a", "Apple", 3., "o1", "2026-12-01"),
        entry("b", "Pear", 1., "o2", "2026-12-15"),
        entry("c", "Plum", 2., "o1", "2026-12-15"),
    ]
}

/// Each of the people in a field opens their own profile.
#[gpui_kit::test]
fn people_in_a_field(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let mut one = entry("a", "Apple", 3., "o1", "2026-12-01");
    one["values"]["who"]["value"] = json!([{"accountId": "kim"}, {"accountId": "sam"}]);
    put(&mut app, None, Some(vec![one]));
    choose(&mut app, 0, 0);
    press(&mut app, "o");
    settle(&mut app);
    click_id(&mut app, "panel-who-1-person-0");
    let sam = WikiScreen::Person { id: "sam".into() };
    assert_eq!(here(&mut app), Screen::Wiki(sam));
}

fn put(app: &mut TestApp, fields: Option<Vec<Json>>, entries: Option<Vec<Json>>) {
    wiki(app, |store| {
        let views = vec![json!({"id": "v1", "name": "Everyone's", "type": "table"})];
        store
            .put_database(DATABASE, fields, entries, views, Utc::now())
            .unwrap();
    });
    says(app, WikiEvent::Changed(vec![DATABASE]));
    wait(app);
}

/// Another thread reads and writes it.
fn wait(app: &mut TestApp) {
    app.wait(std::time::Duration::from_millis(300));
    settle(app);
}

fn place(app: &mut TestApp) {
    wiki(app, |store| {
        let database = Content {
            kind: Of::Database,
            ..content(DATABASE, "Fruit")
        };
        store.put_content(&[database]).unwrap();
    });
}

fn start(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = open(cx);
    place(&mut app);
    put(&mut app, Some(fields()), Some(three()));
    resize(&mut app, 1400., 800.);
    go(&mut app, DATABASE);
    wait(&mut app);
    app
}

fn view(app: &mut TestApp) -> Entity<DatabaseView> {
    on_page(app, |page, _| page.database.clone().unwrap())
}

fn read<R>(app: &mut TestApp, act: impl FnOnce(&DatabaseView) -> R) -> R {
    let view = view(app);
    app.cx.read(|cx| act(view.read(cx)))
}

fn change(app: &mut TestApp, act: impl FnOnce(&mut View)) {
    let view = view(app);
    app.window(|_, cx| view.update(cx, |it, cx| it.change_view(act, cx)));
    settle(app);
}

fn open_section(app: &mut TestApp, section: Section) {
    let view = view(app);
    app.window(|window, cx| view.update(cx, |it, cx| it.open_section(section, window, cx)));
    settle(app);
}

/// The ids of the entries that show.
fn shown(app: &mut TestApp) -> Vec<String> {
    read(app, |it| {
        let entries = it.data.shown.entries.iter();
        entries.map(|it| it.id.clone()).collect()
    })
}

fn chosen(app: &mut TestApp) -> Option<(usize, usize)> {
    let view = view(app);
    app.cx
        .read(|cx| view.read(cx).table.read(cx).delegate().chosen)
}

fn choose(app: &mut TestApp, row: usize, column: usize) {
    let view = view(app);
    app.window(|window, cx| {
        view.update(cx, |it, cx| {
            it.go(row, column, cx);
            it.focus(cx).focus(window, cx);
        });
    });
    settle(app);
}

fn edits(app: &mut TestApp) -> Vec<WikiEdit> {
    wait(app);
    wiki(app, |store| store.edits().unwrap())
}

fn value(app: &mut TestApp, entry: &str, field: &str) -> Value {
    read(app, |it| it.data.entry(entry).unwrap().value(field).clone())
}

fn on(id: &str, name: &str) -> On {
    On {
        id: id.into(),
        name: name.into(),
    }
}

fn rule(id: &str, name: &str, test: Test, wanted: Wanted) -> Filter {
    Filter::Rule(Rule {
        on: on(id, name),
        test,
        wanted,
    })
}

fn last_said(app: &mut TestApp) -> String {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).last_said().to_string())
}

#[gpui_kit::test]
fn never_opened_in_the_browser(cx: &mut TestAppContext) {
    let mut app = open(cx);
    place(&mut app);
    go(&mut app, DATABASE);
    wait(&mut app);
    assert!(has_label(&mut app, "Getting the entries…"));
    says(&mut app, WikiEvent::CantOpen(DATABASE, Asked::Offline));
    assert!(has_label(
        &mut app,
        "This database isn't on this computer yet"
    ));

    put(&mut app, None, None);
    assert!(has_label(&mut app, "Nobody opened this database yet"));
    click_id(&mut app, "ask-database-again");
    assert!(read(&mut app, |it| it.asks));
    click_id(&mut app, "open-in-browser");
    let url = app.cx.opened_url().unwrap();
    assert!(url.contains(&format!("/database/{DATABASE}")), "{url}");
    // Someone opened it, and the entries come by themselves.
    put(&mut app, Some(fields()), Some(three()));
    assert!(!is_on_screen(&mut app, "no-entries"));
    assert_eq!(shown(&mut app), ["a", "b", "c"]);
}

#[gpui_kit::test]
fn fields_come_later(cx: &mut TestAppContext) {
    let mut app = open(cx);
    place(&mut app);
    put(&mut app, None, Some(three()));
    go(&mut app, DATABASE);
    wait(&mut app);
    assert_eq!(shown(&mut app).len(), 3);
    let names = |app: &mut TestApp| {
        read(app, |it| {
            let fields = it.data.shown.fields.iter();
            fields.map(|it| it.name.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(names(&mut app)[0], "Field 1");
    assert!(!is_on_screen(&mut app, "add-entry"));
    put(&mut app, Some(fields()), Some(three()));
    assert_eq!(names(&mut app)[..2], ["Name", "Price"]);
    assert!(is_on_screen(&mut app, "add-entry"));
}

#[gpui_kit::test]
fn field_deleted_elsewhere(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change(&mut app, |view| {
        let cheap = rule("price", "Price", Test::Less, Wanted::Number(3.));
        view.filters = Filter::All(vec![cheap]);
        let on = on("name", "Name");
        view.sorts = vec![Sort { on, is_down: true }];
    });
    assert_eq!(shown(&mut app), ["c", "b"]);
    let mut left = fields();
    left.remove(1);
    put(&mut app, Some(left), Some(three()));
    // The sorting goes on.
    assert_eq!(shown(&mut app), ["c", "b", "a"]);
    let notes = {
        let view = view(&mut app);
        app.window(|_, cx| view.update(cx, |it, cx| it.notes(cx)))
    };
    let text = "The filter on Price doesn't work: that field is gone";
    assert!(notes.iter().any(|it| it.is_problem && it.text == text));
    open_section(&mut app, Section::Filters);
    assert!(is_on_screen(&mut app, "filter-gone"));
    click_label(&mut app, "Remove the filter on Price");
    settle(&mut app);
    assert!(read(&mut app, |it| it.data.shown.left_out.is_empty()));
}

#[gpui_kit::test]
fn ten_thousand_entries(cx: &mut TestAppContext) {
    let mut app = open(cx);
    place(&mut app);
    let all = (0..10_000).map(|at| {
        let state = if at % 2 == 0 { "o1" } else { "o2" };
        entry(
            &format!("e{at}"),
            &format!("Entry {at}"),
            at as f64,
            state,
            "2026-12-15",
        )
    });
    put(&mut app, Some(fields()), Some(all.collect()));
    go(&mut app, DATABASE);
    wait(&mut app);
    assert_eq!(shown(&mut app).len(), 10_000);
    for layout in super::LAYOUTS {
        change(&mut app, |view| view.layout = layout);
        // Only what is near the view is drawn.
        for id in ["cell", "day-entry-e9999", "card-0-e9999", "card-2-e9999"] {
            let drawn = count(&mut app, id);
            assert!(drawn < 400, "{layout:?} draws {drawn} of {id}");
        }
    }
    change(&mut app, |view| view.layout = Layout::Table);
    choose(&mut app, 0, 1);
    // Not a text, so this is the same key on a Mac.
    app.window(|window, cx| window.press("secondary-end", cx));
    settle(&mut app);
    click_id(&mut app, "search-entries");
    type_text(&mut app, "entry 777");
    settle(&mut app);
    assert_eq!(shown(&mut app).len(), 11);
}

#[gpui_kit::test]
fn read_only_field(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // Confluence has no request to change people.
    choose(&mut app, 0, 6);
    press(&mut app, "enter");
    settle(&mut app);
    assert!(read(&mut app, |it| it.editing.is_none()));
    assert!(matches!(
        read(&mut app, |it| it.panel.clone()),
        None | Some(Panel::Entry(_))
    ));
    let label = {
        let view = view(&mut app);
        app.cx.read(|cx| {
            use gpui_kit::component::table::TableDelegate;
            let table = view.read(cx).table.read(cx);
            table.delegate().cell_label(0, 6, cx).unwrap()
        })
    };
    assert_eq!(label, "Who: Sam. Only in the browser");

    // Nothing at all, for someone who may only look.
    wiki(&mut app, |store| {
        let database = Content {
            kind: Of::Database,
            operations: Some(vec!["read".into()]),
            ..content(DATABASE, "Fruit")
        };
        store.put_content(&[database]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![DATABASE]));
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "add-entry"));
    choose(&mut app, 0, 1);
    press(&mut app, "enter");
    settle(&mut app);
    assert!(read(&mut app, |it| it.editing.is_none()));
    let said = last_said(&mut app);
    assert!(said.contains("doesn't allow you"), "{said}");
}

/// Nobody pressed a cell yet, such as after the palette.
#[gpui_kit::test]
fn keyboard_from_the_start(cx: &mut TestAppContext) {
    let mut app = start(cx);
    press(&mut app, "shift");
    let view = view(&mut app);
    app.window(|window, cx| {
        let focus = view.read(cx).focus(cx);
        focus.focus(window, cx);
    });
    settle(&mut app);
    assert_eq!(chosen(&mut app), Some((0, 1)));
    press(&mut app, "down");
    assert_eq!(chosen(&mut app), Some((1, 1)));
    press(&mut app, "o");
    settle(&mut app);
    assert!(read(&mut app, |it| it.panel == Some(Panel::Entry("b".into()))));
}

/// The keyboard goes on from the same place when the chosen entry is gone.
#[gpui_kit::test]
fn chosen_entry_deleted_elsewhere(cx: &mut TestAppContext) {
    let mut app = start(cx);
    choose(&mut app, 1, 2);
    let mut left = three();
    left.remove(1);
    put(&mut app, Some(fields()), Some(left));
    assert_eq!(shown(&mut app), ["a", "c"]);
    assert_eq!(chosen(&mut app), Some((1, 2)));
    // The last one goes to the one above it.
    put(&mut app, Some(fields()), Some(three()[..1].to_vec()));
    assert_eq!(chosen(&mut app), Some((0, 2)));
}

/// The one that takes its place isn't changed by the next Enter, also when someone holds the key.
#[gpui_kit::test]
fn enter_changes_only_what_someone_chose(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change(&mut app, |view| {
        let open = rule("done", "Done", Test::Is, Wanted::Checked(false));
        view.filters = Filter::All(vec![open]);
    });
    choose(&mut app, 1, 5);
    for _ in 0..3 {
        press(&mut app, "enter");
        settle(&mut app);
    }
    assert_eq!(shown(&mut app), ["a", "c"]);
    assert_eq!(chosen(&mut app), Some((1, 5)));
    assert_eq!(edits(&mut app).len(), 1);
    // After going to a cell it does.
    press(&mut app, "up");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(shown(&mut app), ["c"]);
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx);
    choose(&mut app, 0, 1);
    press(&mut app, "down");
    assert_eq!(chosen(&mut app), Some((1, 1)));
    // Change the cell, and go on to the next one.
    press(&mut app, "enter");
    settle(&mut app);
    type_text(&mut app, "Quince");
    press(&mut app, "enter");
    assert!(matches!(
        value(&mut app, "b", "name"),
        Value::Text { plain, .. } if plain == "Quince"
    ));
    assert_eq!(edits(&mut app).len(), 1);
    // Escape leaves it as it was.
    press(&mut app, "enter");
    settle(&mut app);
    type_text(&mut app, "Nothing");
    press(&mut app, "escape");
    settle(&mut app);
    assert!(read(&mut app, |it| it.editing.is_none()));
    assert_eq!(edits(&mut app).len(), 1);

    // Its panel, and back to the same cell.
    press(&mut app, "o");
    settle(&mut app);
    let is_open = |app: &mut TestApp| read(app, |it| it.panel == Some(Panel::Entry("b".into())));
    assert!(is_open(&mut app));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(read(&mut app, |it| it.panel.is_none()));
    assert_eq!(chosen(&mut app), Some((1, 1)));
    press(&mut app, "o");
    settle(&mut app);
    assert!(is_open(&mut app));
    press(&mut app, "escape");
    settle(&mut app);

    // The menu of the entry.
    press(&mut app, "shift-f10");
    settle(&mut app);
    click_in_menu(&mut app, "Copy link");
    settle(&mut app);
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(copied.ends_with("?entryId=b"), "{copied}");

    // The other layouts have the same keys.
    for layout in [
        Layout::Cards,
        Layout::Board,
        Layout::Calendar,
        Layout::Timeline,
    ] {
        change(&mut app, |view| view.layout = layout);
        let view = view(&mut app);
        app.window(|window, cx| {
            view.update(cx, |it, cx| {
                it.cursor = Some("a".into());
                it.focus(cx).focus(window, cx);
            });
        });
        settle(&mut app);
        press(
            &mut app,
            if layout == Layout::Cards {
                "right"
            } else {
                "down"
            },
        );
        settle(&mut app);
        let now = read(&mut app, |it| it.cursor.clone());
        let next = if layout == Layout::Board { "c" } else { "b" };
        assert_eq!(now.as_deref(), Some(next), "{layout:?}");
        press(&mut app, "enter");
        settle(&mut app);
        assert!(read(&mut app, |it| it.panel.is_some()), "{layout:?}");
        press(&mut app, "escape");
        settle(&mut app);
        assert!(read(&mut app, |it| it.panel.is_none()), "{layout:?}");
        let focus = app.window(|window, cx| view.read(cx).focus(cx).is_focused(window));
        assert!(focus, "{layout:?}");
    }
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = start(cx);
    for label in [
        "Search entries",
        "Add entry",
        "Layout: Table",
        "Open Apple",
        "3 entries",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
    click_label(&mut app, "Open Apple");
    settle(&mut app);
    for label in [
        "Actions for Apple",
        "Change Price: 3",
        "Who: Sam",
        "Close panel",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
    change(&mut app, |view| view.layout = Layout::Cards);
    let card = "Plum. Price: 2. State: Open. Day: 15 Dec 2026. Done: No. Who: Sam";
    let found = app.window(|window, _| {
        let cards = window.find_all("card-0-c");
        cards
            .first()
            .and_then(|it| it.label().map(|it| it.to_string()))
    });
    assert_eq!(found.as_deref(), Some(card));
    change(&mut app, |view| view.layout = Layout::Board);
    for label in [
        "Board by State",
        "No State",
        "Open",
        "Closed",
        "Add entry in Closed",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
}

#[gpui_kit::test]
fn change_and_add(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // A checkbox goes at once.
    choose(&mut app, 0, 5);
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(value(&mut app, "a", "done"), Value::Checked(true));
    assert_eq!(edits(&mut app).len(), 1);
    // From the copy it is the same.
    says(&mut app, WikiEvent::Edits);
    wait(&mut app);
    assert_eq!(value(&mut app, "a", "done"), Value::Checked(true));

    click_id(&mut app, "add-entry");
    wait(&mut app);
    let new = shown(&mut app).pop().unwrap();
    assert!(new.starts_with("new:"));
    // It opens, so someone can fill it in.
    let panel = read(&mut app, |it| it.panel.clone());
    assert_eq!(panel, Some(Panel::Entry(new.clone())));
    says(
        &mut app,
        WikiEvent::MadeEntry {
            database: DATABASE,
            was: new,
            id: "d".into(),
        },
    );
    let panel = read(&mut app, |it| it.panel.clone());
    assert_eq!(panel, Some(Panel::Entry("d".into())));
}

#[gpui_kit::test]
fn typed_at_the_end(cx: &mut TestAppContext) {
    let mut app = start(cx);
    choose(&mut app, 0, 1);
    press(&mut app, "enter");
    settle(&mut app);
    type_text(&mut app, "Still typing");
    let shell = app.shell();
    app.window(|_, cx| shell.update(cx, |shell, cx| shell.save_open_pages(cx)));
    assert_eq!(edits(&mut app).len(), 1);
}

#[gpui_kit::test]
fn typed_and_gone(cx: &mut TestAppContext) {
    let mut app = start(cx);
    choose(&mut app, 0, 1);
    press(&mut app, "enter");
    settle(&mut app);
    type_text(&mut app, "Still typing");
    // This person lost the page, or it closed in another way.
    on_page(&mut app, |page, cx| {
        page.database = None;
        cx.notify();
    });
    assert_eq!(edits(&mut app).len(), 1);
}

#[gpui_kit::test]
fn changed_while_hidden(cx: &mut TestAppContext) {
    let mut app = start(cx);
    go(&mut app, 2);
    put(&mut app, Some(fields()), Some(three()[..2].to_vec()));
    go(&mut app, DATABASE);
    wait(&mut app);
    assert_eq!(shown(&mut app), ["a", "b"]);
}

#[gpui_kit::test]
fn not_taken(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let refuse = |app: &mut TestApp, state: &WikiState| {
        let id = edits(app)[0].id;
        wiki(app, |store| store.stand_in_state(id, state).unwrap());
        says(app, WikiEvent::Edits);
        wait(app);
    };
    choose(&mut app, 0, 5);
    press(&mut app, "enter");
    refuse(&mut app, &WikiState::Refused(Why::EntryGone));
    assert!(has_label(&mut app, "1 change needs you"));
    // Only here, and not above the database too.
    assert_eq!(count(&mut app, "change-again"), 0);
    click_id(&mut app, "show-stopped");
    click_label(&mut app, "Undo");
    wait(&mut app);
    assert!(edits(&mut app).is_empty());
    assert_eq!(value(&mut app, "a", "done"), Value::Checked(false));
    assert!(!has_label(&mut app, "1 change needs you"));

    choose(&mut app, 0, 5);
    press(&mut app, "enter");
    refuse(&mut app, &WikiState::Conflict);
    click_label(&mut app, "Use mine");
    wait(&mut app);
    assert!(edits(&mut app)[0].state == WikiState::Waiting);
    refuse(&mut app, &WikiState::Conflict);
    click_label(&mut app, "Use theirs");
    wait(&mut app);
    assert!(edits(&mut app).is_empty());
}

/// A change of something that is gone has no place in the panel, and still needs an answer.
#[gpui_kit::test]
fn not_taken_and_gone(cx: &mut TestAppContext) {
    let mut app = start(cx);
    for row in [0, 1] {
        choose(&mut app, row, 5);
        press(&mut app, "enter");
        settle(&mut app);
    }
    let all: Vec<_> = edits(&mut app).iter().map(|it| it.id).collect();
    assert_eq!(all.len(), 2);
    wiki(&mut app, |store| {
        for id in all {
            let state = WikiState::Refused(Why::EntryGone);
            store.stand_in_state(id, &state).unwrap();
        }
    });
    put(&mut app, Some(fields()), Some(three()[1..].to_vec()));
    let gone = "Your change of Done on an entry that is gone didn't arrive";
    let starts = |app: &mut TestApp, with: &str| {
        let said = app.window(|window, _| {
            let all = window.find_all_by_role(gpui_kit::Role::Note);
            let all = all
                .into_iter()
                .filter_map(|it| it.label().map(|it| it.to_string()));
            all.collect::<Vec<_>>()
        });
        said.iter().any(|it| it.starts_with(with))
    };
    assert!(starts(&mut app, gone));
    // The other one still has its place.
    assert!(has_label(&mut app, "1 change needs you"));
    click_id(&mut app, "show-stopped");
    assert!(read(&mut app, |it| it.panel == Some(Panel::Entry("b".into()))));
    click_id(&mut app, "close-panel");
    click_label(&mut app, "Undo");
    wait(&mut app);
    assert_eq!(edits(&mut app).len(), 1);
    assert!(!starts(&mut app, gone));

    let mut fields = fields();
    fields.retain(|it| it["id"] != "done");
    put(&mut app, Some(fields), Some(three()[1..].to_vec()));
    assert!(starts(
        &mut app,
        "Your change of a field that is gone on Pear"
    ));
    click_label(&mut app, "Undo");
    wait(&mut app);
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn escape_in_a_long_text(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // Only then it hears that the keyboard went elsewhere.
    app.window(|window, _| window.activate_window());
    let name = |app: &mut TestApp| match value(app, "a", "name") {
        Value::Text { plain, .. } => plain,
        other => panic!("{other:?}"),
    };
    click_id(&mut app, ("open-entry", 0usize));
    settle(&mut app);
    click_id(&mut app, "edit-name");
    settle(&mut app);
    type_text(&mut app, "Other ");
    press(&mut app, "escape");
    settle(&mut app);
    click_label(&mut app, "Keep editing");
    // The keyboard comes back after the question went.
    wait(&mut app);
    assert!(edits(&mut app).is_empty());
    assert!(read(&mut app, |it| it.editing.is_some()));
    // It has the keyboard again.
    type_text(&mut app, "still ");
    press(&mut app, "escape");
    settle(&mut app);
    click_label(&mut app, "Discard");
    settle(&mut app);
    wait(&mut app);
    assert!(read(&mut app, |it| it.editing.is_none()));
    assert!(edits(&mut app).is_empty());
    assert_eq!(name(&mut app), "Apple");

    // Going elsewhere after "Keep editing" still saves it.
    click_id(&mut app, "edit-name");
    settle(&mut app);
    type_text(&mut app, "Other ");
    press(&mut app, "escape");
    settle(&mut app);
    click_label(&mut app, "Keep editing");
    // The keyboard comes back after the question went.
    wait(&mut app);
    click_id(&mut app, "search-entries");
    wait(&mut app);
    assert!(read(&mut app, |it| it.editing.is_none()));
    assert_eq!(edits(&mut app).len(), 1);
    assert!(name(&mut app).contains("Other"));
}

/// A day is the same one in a cell, on a calendar and for a filter.
#[gpui_kit::test]
fn one_time_zone(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let mut fields = fields();
    fields[3] =
        json!({"id": "day", "name": "Day", "type": "date", "settings": {"includesTime": true}});
    let all = (0..24).map(|hour| {
        let time = format!("2026-12-15T{hour:02}:30:00Z");
        entry(&format!("e{hour}"), "One", 1., "o1", &time)
    });
    put(&mut app, Some(fields), Some(all.collect()));
    change(&mut app, |view| view.layout = Layout::Calendar);
    read(&mut app, |it| {
        assert_eq!(it.days.entries.len(), 24);
        for (day, at) in &it.days.entries {
            let entry = &it.data.shown.entries[*at];
            let words = it.data.words(&it.database.fields[3], entry);
            let shown = crate::panel::day_text(*day);
            assert!(
                words.starts_with(&format!("{shown}, ")),
                "{words} on {shown}"
            );
        }
    });
    // Another day, at the same time.
    let was = read(&mut app, |it| {
        it.data
            .words(&it.database.fields[3], &it.data.shown.entries[0])
    });
    app.window(|window, cx| window.drag_to("day-entry-e0", "day-2026-12-10", cx));
    settle(&mut app);
    let is = read(&mut app, |it| {
        let entry = it.data.entry("e0").unwrap();
        it.data.words(&it.database.fields[3], entry)
    });
    let time = was.split_once(", ").unwrap().1;
    assert_eq!(is, format!("10 Dec 2026, {time}"));
}

#[gpui_kit::test]
fn on_the_board(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change(&mut app, |view| view.layout = Layout::Board);
    let columns = |app: &mut TestApp| {
        read(app, |it| {
            let columns = it.lists.columns.iter();
            columns.map(|it| it.entries.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(columns(&mut app), [vec![], vec![0, 2], vec![1]]);
    let to = Tag {
        id: "o2".into(),
        label: "Closed".into(),
    };
    let view = view(&mut app);
    app.window(|_, cx| view.update(cx, |it, cx| it.move_card("a", Some("o1"), Some(&to), cx)));
    settle(&mut app);
    assert_eq!(columns(&mut app), [vec![], vec![2], vec![0, 1]]);
    app.window(|_, cx| view.update(cx, |it, cx| it.move_card("a", Some("o2"), None, cx)));
    settle(&mut app);
    assert_eq!(columns(&mut app), [vec![0], vec![2], vec![1]]);
    // Both are the same cell.
    assert_eq!(edits(&mut app).len(), 1);
    // By hand: "b" from the third column to the second.
    app.window(|window, cx| {
        window.drag_to("card-2-b", ("board-column", 1usize), cx);
    });
    settle(&mut app);
    assert_eq!(columns(&mut app), [vec![0], vec![1, 2], vec![]]);
}

/// "No State" takes away more than the tag of the column that it came from, and says so.
#[gpui_kit::test]
fn all_tags_away(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let mut all = three();
    all[0]["values"]["state"]["value"] =
        json!([{"id": "o1", "label": "Open"}, {"id": "o2", "label": "Closed"}]);
    put(&mut app, Some(fields()), Some(all));
    change(&mut app, |view| view.layout = Layout::Board);
    let view = view(&mut app);
    app.window(|_, cx| view.update(cx, |it, cx| it.move_card("a", Some("o1"), None, cx)));
    settle(&mut app);
    assert_eq!(value(&mut app, "a", "state"), Value::Empty);
    assert_eq!(last_said(&mut app), "Took Open, Closed away from Apple");
}

/// Each is as wide as the next one, whatever is in it, and none runs off the screen.
#[gpui_kit::test]
fn cards_in_a_grid(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change(&mut app, |view| view.layout = Layout::Cards);
    let cards = ["card-0-a", "card-0-b", "card-0-c"];
    let cards = cards.map(|id| app.window(|window, _| window.find(id).bounds()));
    assert_eq!(cards[0].size.width, cards[1].size.width);
    assert_eq!(cards[0].size.width, cards[2].size.width);
    let across = read(&mut app, |it| {
        it.body_width() / f32::from(cards[0].size.width)
    });
    assert!((across as usize) >= 3, "{across}");
}

/// The panel covers the entries, so it has the keyboard, also after a click.
#[gpui_kit::test]
fn escape_in_a_narrow_window(cx: &mut TestAppContext) {
    let mut app = start(cx);
    resize(&mut app, 720., 640.);
    click_id(&mut app, "open-filters");
    settle(&mut app);
    assert!(read(&mut app, |it| it.panel.is_some()));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(read(&mut app, |it| it.panel.is_none()));

    // Another layout is something else to look at.
    click_id(&mut app, "open-filters");
    click_id(&mut app, "layout");
    click_in_menu(&mut app, "Board");
    settle(&mut app);
    assert!(read(&mut app, |it| it.panel.is_none()));
    assert!(is_on_screen(&mut app, "database-board"));
    // And the keyboard goes there.
    let view = view(&mut app);
    assert!(app.window(|window, cx| view.read(cx).focus.contains_focused(window, cx)));
}

#[gpui_kit::test]
fn escape_after_a_click(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change(&mut app, |view| view.layout = Layout::Cards);
    click_id(&mut app, "card-0-b");
    assert!(read(&mut app, |it| it.panel.is_some()));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(read(&mut app, |it| it.panel.is_none()));
}

#[gpui_kit::test]
fn keyboard_on_a_calendar(cx: &mut TestAppContext) {
    let mut app = start(cx);
    let days = ["2026-12-01", "2026-12-15", "2026-12-30"];
    let all = days.iter().enumerate();
    let all = all.map(|(at, day)| entry(&format!("e{at}"), "One", 1., "o1", day));
    put(&mut app, Some(fields()), Some(all.collect()));
    change(&mut app, |view| view.layout = Layout::Calendar);
    resize(&mut app, 1280., 640.);
    let view = view(&mut app);
    app.window(|window, cx| {
        view.update(cx, |it, cx| {
            it.look_at("2026-12-01".parse().unwrap(), cx);
            it.focus.focus(window, cx);
        });
    });
    settle(&mut app);
    for (key, id) in [("end", "day-entry-e2"), ("home", "day-entry-e0")] {
        press(&mut app, key);
        wait(&mut app);
        let (chip, room) = app.window(|window, _| {
            let room = window.find("database-calendar").bounds();
            (window.find(id).bounds(), room)
        });
        assert!(chip.bottom() <= room.bottom(), "{key}: {chip:?} {room:?}");
        assert!(chip.top() >= room.top(), "{key}");
    }
}

#[gpui_kit::test]
fn filters_and_views(cx: &mut TestAppContext) {
    let mut app = start(cx);
    open_section(&mut app, Section::Filters);
    click_label(&mut app, "Add filter: Add filter");
    settle(&mut app);
    click_in_menu(&mut app, "Name");
    settle(&mut app);
    // Unfinished, so it does nothing yet.
    assert_eq!(shown(&mut app).len(), 3);
    type_text(&mut app, "pl");
    settle(&mut app);
    assert_eq!(shown(&mut app), ["a", "c"]);
    assert!(has_label(&mut app, "Filter (1)"));

    change(&mut app, |view| {
        view.sums.insert("price".into(), SumKind::Sum);
        view.size = CardSize::Large;
    });
    assert!(has_label(&mut app, "Price: Sum 5"));

    // It is the same when someone comes back.
    go(&mut app, 2);
    go(&mut app, DATABASE);
    wait(&mut app);
    assert_eq!(shown(&mut app), ["a", "c"]);
    // The views of Confluence open in the browser.
    click_label(&mut app, "Views on this computer: Views");
    settle(&mut app);
    let label = "Everyone's. Its filters aren't shared. Open in browser";
    click_label(&mut app, label);
    let url = app.cx.opened_url().unwrap();
    assert!(url.ends_with("?savedViewId=v1"), "{url}");
}

#[gpui_kit::test]
fn a_link_to_an_entry(cx: &mut TestAppContext) {
    let mut app = open(cx);
    place(&mut app);
    put(&mut app, Some(fields()), Some(three()));
    let to = |id: &str| format!("{SITE}/wiki/spaces/HR/database/{DATABASE}?entryId={id}");
    follow(&mut app, &to("b"), How::Here);
    wait(&mut app);
    let panel = read(&mut app, |it| it.panel.clone());
    assert_eq!(panel, Some(Panel::Entry("b".into())));
    follow(&mut app, &to("gone"), How::Here);
    app.wait(std::time::Duration::from_secs(11));
    settle(&mut app);
    assert_eq!(last_said(&mut app), "That entry isn't in this database");
}

/// Nobody knows what is in a database that Confluence doesn't give.
#[gpui_kit::test]
fn a_link_to_an_unknown_entry(cx: &mut TestAppContext) {
    let mut app = open(cx);
    place(&mut app);
    put(&mut app, None, None);
    let to = format!("{SITE}/wiki/spaces/HR/database/{DATABASE}?entryId=b");
    follow(&mut app, &to, How::Here);
    app.wait(std::time::Duration::from_secs(11));
    settle(&mut app);
    assert_eq!(last_said(&mut app), "Jirst can't get that entry now");
}

/// The first time, a database can take longer than anything else that a link goes to.
#[gpui_kit::test]
fn a_link_before_the_entries(cx: &mut TestAppContext) {
    let mut app = open(cx);
    place(&mut app);
    let to = format!("{SITE}/wiki/spaces/HR/database/{DATABASE}?entryId=b");
    follow(&mut app, &to, How::Here);
    app.wait(std::time::Duration::from_secs(25));
    settle(&mut app);
    assert_ne!(last_said(&mut app), "That entry isn't in this database");
    put(&mut app, Some(fields()), Some(three()));
    let panel = read(&mut app, |it| it.panel.clone());
    assert_eq!(panel, Some(Panel::Entry("b".into())));
}

#[gpui_kit::test]
fn files(cx: &mut TestAppContext) {
    let mut app = start(cx);
    // Another kind of value than Jirst knows, for an entry that it can't read.
    let mut all = three();
    all.push(json!("not an entry"));
    put(&mut app, Some(fields()), Some(all));
    let mut save = |label: &str, name: &str| {
        click_id(&mut app, "export");
        click_in_menu(&mut app, label);
        let path = app.dir.path().join(name);
        let to = path.clone();
        app.cx.simulate_new_path_selection(move |_| Some(to));
        wait(&mut app);
        std::fs::read_to_string(path).unwrap()
    };
    let csv = save("CSV, this view", "fruit.csv");
    assert_eq!(csv.lines().count(), 4);
    assert!(csv.contains("Apple"));
    let html = save("Web page (HTML), everything", "fruit.html");
    assert!(html.contains("<table") && html.contains("Plum"));
    let shown = read(&mut app, |it| it.data.shown.clone());
    assert_eq!(shown.unread, 1);
    let missing = super::export::missing(&shown);
    assert_eq!(missing, ". Without 1 entry that Jirst can't read");
}

#[gpui_kit::test]
fn copied(cx: &mut TestAppContext) {
    let mut app = start(cx);
    change(&mut app, |view| {
        view.hidden = ["state", "day", "done", "who"].map(String::from).into();
    });
    let view = view(&mut app);
    app.window(|_, cx| view.update(cx, |it, cx| it.copy_all(cx)));
    settle(&mut app);
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert_eq!(copied, "Name\tPrice\nApple\t3\nPear\t1\nPlum\t2");
}

#[gpui_kit::test]
fn in_a_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    place(&mut app);
    let card = |view: &str| {
        let url = format!("{SITE}/wiki/spaces/HR/database/{DATABASE}{view}");
        json!({"type": "embedCard", "attrs": {"url": url, "layout": "wide"}})
    };
    wiki(&mut app, |store| {
        let doc = vec![line("Above"), card("?savedViewId=v1")];
        store.put_text(4, &text("Below it", doc, 2)).unwrap();
    });
    go(&mut app, 4);
    wait(&mut app);
    assert!(has_label(&mut app, "Database Fruit"));
    assert!(has_label(&mut app, "Getting the entries…"));
    says(&mut app, WikiEvent::CantOpen(DATABASE, Asked::Offline));
    let waits = "Its entries come as soon as there is a connection.";
    assert!(has_label(&mut app, waits));
    says(&mut app, WikiEvent::Problem(None));
    assert!(has_label(&mut app, "Getting the entries…"));
    says(&mut app, WikiEvent::SignIn);
    assert!(!has_label(&mut app, "Getting the entries…"));
    let many = (0..12).map(|at| entry(&format!("e{at}"), "One", 1., "o1", "2026-12-01"));
    put(&mut app, Some(fields()), Some(many.collect()));
    app.wait(std::time::Duration::from_secs(2));
    settle(&mut app);
    assert!(has_label(&mut app, "These are the first 10 of 12 entries."));
    let view = "The view Everyone's has filters that Confluence doesn't share.";
    assert!(has_label(&mut app, view));
    click_label(&mut app, "Open Fruit");
    settle(&mut app);
    let now = with(&mut app, |shell, _, cx| {
        shell.open_page().map(|it| it.read(cx).id)
    });
    assert_eq!(now, Some(DATABASE));
}
