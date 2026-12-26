//! Links, child items and the parent, on the screen.

use jirst_core::{edits::LinkEnd, forms::May};

use super::*;
use crate::{
    board::tests::subtask,
    create::{
        last_type,
        tests::{dialog, know, new_ones, story},
    },
    panel::Panel,
    table::ItemTable,
};

const LINKS: &str = "Linked work items table";
const CHILDREN: &str = "Child items table";

fn relates() -> Value {
    json!({"id": "2", "name": "Relates", "inward": "relates to", "outward": "relates to"})
}

fn blocks() -> Value {
    json!({"id": "1", "name": "Blocks", "inward": "is blocked by", "outward": "blocks"})
}

pub(super) fn end(id: u64) -> Value {
    json!({"id": id.to_string(), "key": format!("AB-{id}"), "fields": {"summary": format!("Work item {id}")}})
}

pub(super) fn epic(id: u64, fields: Value) -> WorkItem {
    let mut all = fields;
    all["issuetype"] = json!({"id": "10", "name": "Epic"});
    item(id, TO_DO, all)
}

/// The board with these, room for a whole panel, and everything known and allowed.
pub(super) fn begin(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    let mut app = start(cx, settings("10"), items);
    store(&mut app, |store| {
        let kinds = [blocks(), relates()].map(|json| Reference {
            kind: RefKind::LinkType,
            id: json["id"].as_str().unwrap().into(),
            name: json["name"].as_str().unwrap().into(),
            json,
        });
        store.replace_references(RefKind::LinkType, &kinds).unwrap();
        know(store, "1", story(), &May::everything());
    });
    let large = gpui_kit::size(px(1300.), px(1500.));
    app.cx.simulate_window_resize(app.handle, large);
    app.settle();
    app
}

fn panel(app: &mut TestApp) -> Entity<Panel> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).panel().clone())
}

/// Has the panel ask this Jira.
fn asks(app: &mut TestApp, prepare: impl FnOnce(&Fake)) -> Arc<Fake> {
    let fake = Arc::new(Fake::default());
    prepare(&fake);
    let to_ask = fake.clone();
    panel(app).update(app.cx, |panel, _| panel.questions = Some(to_ask));
    fake
}

/// Opens a work item in the panel, and draws it twice: a table learns its room by drawing.
fn show(app: &mut TestApp, id: u64) {
    app.click(format!("card-AB-{id}"));
    app.window(|_, _| {});
    app.window(|_, _| {});
}

/// The dialogs and lists open a moment later.
pub(super) fn wait(app: &mut TestApp) {
    app.window(|_, _| {});
    app.wait(std::time::Duration::from_millis(300));
    app.window(|_, _| {});
}

fn click(app: &mut TestApp, id: &str) {
    app.click(id.to_string());
    wait(app);
}

fn links_of(app: &mut TestApp, id: u64) -> Vec<String> {
    let item = store(app, |store| {
        store.work_item(&format!("AB-{id}")).unwrap().unwrap()
    });
    let links = item.fields["issuelinks"].as_array().cloned();
    let links = links.unwrap_or_default().into_iter().map(|it| {
        let (side, end) = match it["outwardIssue"].is_object() {
            true => ("outward", "outwardIssue"),
            false => ("inward", "inwardIssue"),
        };
        let relation = it["type"][side].as_str().unwrap();
        format!("{relation} {}", it[end]["key"].as_str().unwrap())
    });
    links.collect()
}

fn table(app: &mut TestApp, name: &str) -> Entity<ItemTable> {
    let panel = panel(app);
    app.cx.read(|cx| panel.read(cx).table(name).unwrap())
}

/// The keys in a table, from top to bottom.
fn keys(app: &mut TestApp, name: &str) -> Vec<String> {
    let table = table(app, name);
    app.cx.read(|cx| table.read(cx).keys(cx))
}

fn columns(app: &mut TestApp, name: &str) -> Vec<String> {
    let table = table(app, name);
    app.cx.read(|cx| table.read(cx).columns(cx))
}

/// Chooses another relation in the link dialog.
fn relation(app: &mut TestApp, name: &str) {
    click_label(app, "Relation, required: is blocked by");
    wait(app);
    type_text(app, name);
    press(app, "enter");
    wait(app);
}

fn opened(app: &mut TestApp) -> String {
    let panel = panel(app);
    let id = app.cx.read(|cx| panel.read(cx).item().unwrap());
    store(app, |store| store.key_of(id).unwrap().unwrap())
}

fn four() -> Vec<WorkItem> {
    (1..=4).map(|id| item(id, TO_DO, json!({}))).collect()
}

#[gpui_kit::test]
fn add_a_link(cx: &mut TestAppContext) {
    let mut app = begin(cx, four());
    show(&mut app, 1);
    click(&mut app, "add-link");
    // Every direction has its own name, and one that is the same both ways is there once.
    click_label(&mut app, "Relation, required: is blocked by");
    wait(&mut app);
    let offered = rows(&mut app);
    for name in ["is blocked by", "blocks", "relates to"] {
        let found = offered.iter().filter(|it| it.starts_with(name));
        assert_eq!(found.count(), 1, "{name} in {offered:?}");
    }
    type_text(&mut app, "blocks");
    press(&mut app, "enter");
    wait(&mut app);
    // By key, by words and by a link that someone pasted.
    click_label(&mut app, "Search by key, words or link");
    for text in [
        "AB-2",
        "item 3",
        "https://example.atlassian.net/browse/AB-4",
    ] {
        type_text(&mut app, text);
        wait(&mut app);
        press(&mut app, "enter");
        wait(&mut app);
    }
    assert_eq!(
        links_of(&mut app, 1),
        ["blocks AB-2", "blocks AB-3", "blocks AB-4"]
    );
    // The other end has it from its side at once.
    assert_eq!(links_of(&mut app, 3), ["is blocked by AB-1"]);
    click(&mut app, "close-link");
    assert_eq!(keys(&mut app, LINKS), ["AB-2", "AB-3", "AB-4"]);

    // The next one starts with the relation of the last one.
    click(&mut app, "add-link");
    assert!(has_label(&mut app, "Relation, required: blocks"));
}

/// One that isn't in the local copy can be linked too, by its key.
#[gpui_kit::test]
fn link_to_one_elsewhere(cx: &mut TestAppContext) {
    let mut app = begin(cx, four());
    let fake = jira(&mut app, Fake::default());
    fake.keys.lock().unwrap().insert("ZZ-9".into(), 900);
    show(&mut app, 1);
    click(&mut app, "add-link");
    type_text(&mut app, "ZZ-9");
    wait(&mut app);
    press(&mut app, "enter");
    wait(&mut app);
    assert_eq!(links_of(&mut app, 1), ["is blocked by ZZ-9"]);
    // Not a second time, also not when the dialog opens again.
    click(&mut app, "close-link");
    click(&mut app, "add-link");
    type_text(&mut app, "ZZ-9");
    wait(&mut app);
    assert!(rows(&mut app).is_empty());
    press(&mut app, "secondary-a");
    // Jira doesn't have this one.
    type_text(&mut app, "ZZ-8");
    wait(&mut app);
    press(&mut app, "enter");
    assert_eq!(links_of(&mut app, 1).len(), 1);
}

#[gpui_kit::test]
fn not_itself_or_twice(cx: &mut TestAppContext) {
    let link = json!([{"id": "70", "type": blocks(), "inwardIssue": end(2)}]);
    let mut items = four();
    items[0].fields["issuelinks"] = link;
    let mut app = begin(cx, items);
    show(&mut app, 1);
    click(&mut app, "add-link");
    type_text(&mut app, "Work item");
    wait(&mut app);
    let mut offered = rows(&mut app);
    offered.sort();
    assert_eq!(offered, ["AB-3 Work item 3", "AB-4 Work item 4"]);
    // In another way it isn't linked yet.
    relation(&mut app, "relates");
    let offered = rows(&mut app);
    assert!(
        offered.contains(&"AB-2 Work item 2".to_string()),
        "{offered:?}"
    );
    assert!(!offered.contains(&"AB-1 Work item 1".to_string()));
}

#[gpui_kit::test]
fn create_linked(cx: &mut TestAppContext) {
    let mut app = begin(cx, four());
    show(&mut app, 1);
    click(&mut app, "add-link");
    click(&mut app, "create-linked");
    assert!(dialog(&mut app));
    let shell = app.shell();
    type_text(&mut app, "Paint the boat");
    press(&mut app, "secondary-enter");
    wait(&mut app);
    assert!(!dialog(&mut app));
    let (new, _) = new_ones(&mut app)[0];
    let made = app.cx.read(|cx| shell.read(cx).item(new).unwrap());
    let link = &made.fields["issuelinks"][0];
    // 1 is blocked by the new one, so the new one blocks 1.
    assert_eq!(link["outwardIssue"]["key"], "AB-1");
    let other = store(&mut app, |store| store.work_item("AB-1").unwrap().unwrap());
    let link = &other.fields["issuelinks"][0];
    assert_eq!(link["inwardIssue"]["id"], new.to_string());
    // It only goes to Jira when the work item is there.
    let edits = edits(&mut app);
    let is_link = |it: &&Edit| matches!(it.change, Change::Link { .. });
    assert_eq!(edits.iter().find(is_link).unwrap().item, new);
}

#[gpui_kit::test]
fn link_from_a_card(cx: &mut TestAppContext) {
    let mut app = begin(cx, four());
    with(&mut app, |shell, window, cx| {
        shell.open_card_menu(2, window, cx)
    });
    click_label(&mut app, "Link work item");
    wait(&mut app);
    assert!(is_on_screen(&mut app, "create-linked"));
    click(&mut app, "close-link");
    show(&mut app, 1);
    press(&mut app, "secondary-k");
    type_text(&mut app, "link work item");
    press(&mut app, "enter");
    wait(&mut app);
    assert!(is_on_screen(&mut app, "create-linked"));
}

#[gpui_kit::test]
fn unlink_from_the_palette(cx: &mut TestAppContext) {
    let mut items = four();
    items[0].fields["issuelinks"] = json!([
        {"id": "70", "type": blocks(), "outwardIssue": end(3)},
        {"id": "71", "type": blocks(), "inwardIssue": end(2)},
    ]);
    items[2].fields["issuelinks"] = json!([{"id": "70", "type": blocks(), "inwardIssue": end(1)}]);
    let mut app = begin(cx, items);
    let choose = |app: &mut TestApp, item: u64, act: &str| {
        show(app, item);
        press(app, "secondary-k");
        type_text(app, act);
        press(app, "enter");
        wait(app);
    };
    // Two, so it asks which one.
    choose(&mut app, 1, "remove link");
    press(&mut app, "down");
    press(&mut app, "enter");
    wait(&mut app);
    assert!(has_label(
        &mut app,
        "Remove the link between AB-1 and AB-3?"
    ));
    click(&mut app, "cancel");
    wait(&mut app);
    // Only one.
    choose(&mut app, 3, "remove link");
    assert!(has_label(
        &mut app,
        "Remove the link between AB-3 and AB-1?"
    ));
    click(&mut app, "ok");
    wait(&mut app);
    assert!(links_of(&mut app, 3).is_empty());
    choose(&mut app, 1, "change parent");
    assert!(is_on_screen(&mut app, "floating"));
}

#[gpui_kit::test]
fn unlink(cx: &mut TestAppContext) {
    let mut items = four();
    items[0].fields["issuelinks"] = json!([{"id": "70", "type": blocks(), "outwardIssue": end(3)}]);
    items[2].fields["issuelinks"] = json!([{"id": "70", "type": blocks(), "inwardIssue": end(1)}]);
    let mut app = begin(cx, items);
    show(&mut app, 1);
    click(&mut app, "remove-70");
    assert!(has_label(
        &mut app,
        "Remove the link between AB-1 and AB-3?"
    ));
    assert_eq!(links_of(&mut app, 1).len(), 1);
    click(&mut app, "ok");
    wait(&mut app);
    assert!(links_of(&mut app, 1).is_empty());
    assert!(links_of(&mut app, 3).is_empty());
    assert!(!is_on_screen(&mut app, "item-AB-3"));
}

fn web_links_of(app: &mut TestApp, id: u64) -> Vec<(String, String)> {
    let all = store(app, |store| store.web_links(id).unwrap());
    all.into_iter().map(|it| (it.title, it.url)).collect()
}

#[gpui_kit::test]
fn web_link(cx: &mut TestAppContext) {
    let mut app = begin(cx, four());
    show(&mut app, 1);
    click(&mut app, "add-web-link");
    press(&mut app, "enter");
    assert!(is_on_screen(&mut app, "web-address"));
    type_text(&mut app, "example.com/quote");
    press(&mut app, "enter");
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "web-address"));
    let address = "https://example.com/quote";
    // Without a name, the address shows.
    let there = web_links_of(&mut app, 1);
    assert_eq!(there, [(address.to_string(), address.to_string())]);
    click_label(&mut app, &format!("{address}, opens in the browser"));
    assert_eq!(app.cx.opened_url().as_deref(), Some(address));

    click_label(&mut app, &format!("Change {address}"));
    wait(&mut app);
    app.click("web-name");
    type_text(&mut app, "The quote");
    press(&mut app, "enter");
    wait(&mut app);
    let there = web_links_of(&mut app, 1);
    assert_eq!(there, [("The quote".to_string(), address.to_string())]);

    click_label(&mut app, "Remove The quote");
    wait(&mut app);
    assert!(has_label(&mut app, "Remove the link to The quote?"));
    app.click("ok");
    wait(&mut app);
    assert!(web_links_of(&mut app, 1).is_empty());
    assert!(!has_label(&mut app, "The quote, opens in the browser"));
}

#[gpui_kit::test]
fn web_links_offline(cx: &mut TestAppContext) {
    let mut app = begin(cx, four());
    let web = |id, title: &str| WebLink {
        id,
        url: format!("https://example.com/{id}"),
        title: title.into(),
        waiting: false,
    };
    store(&mut app, |store| {
        let link = json!({"id": 1, "object": {"url": "https://example.com/1", "title": "Old"}});
        store.save_web_links(1, &[link]).unwrap()
    });
    let fake = asks(&mut app, |_| {});
    show(&mut app, 1);
    wait(&mut app);
    assert!(has_label(&mut app, "Old, opens in the browser"));
    // The connection is back.
    *fake.web_links.lock().unwrap() = Some(vec![web(1, "Old"), web(2, "New")]);
    show(&mut app, 2);
    show(&mut app, 1);
    wait(&mut app);
    assert!(has_label(&mut app, "New, opens in the browser"));
    assert!(has_label(&mut app, "Old, opens in the browser"));
}

#[gpui_kit::test]
fn add_child(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({"parent": end(9)})),
        item(2, TO_DO, json!({})),
        epic(9, json!({})),
    ];
    let mut app = begin(cx, items);
    show(&mut app, 1);
    // Below a story there are only sub-tasks.
    click(&mut app, "add-child");
    assert!(has_label(&mut app, "Work type: Sub-task"));
    for text in ["Sand", "Paint"] {
        type_text(&mut app, text);
        press(&mut app, "enter");
        wait(&mut app);
    }
    let made = new_ones(&mut app);
    let about: Vec<_> = made
        .iter()
        .map(|(_, it)| {
            let parent = it.fields["parent"]["key"].as_str().unwrap();
            let summary = it.fields["summary"].as_str().unwrap();
            format!("{parent} {summary}")
        })
        .collect();
    assert_eq!(about, ["AB-1 Sand", "AB-1 Paint"]);
    // "Create" goes on with the work type from before.
    let used = last_type(made[0].1.space["id"].as_str().unwrap());
    assert_eq!(store(&mut app, |store| store.setting(&used).unwrap()), None);
    assert_eq!(keys(&mut app, CHILDREN).len(), 2);
    assert!(has_label(&mut app, "0 of 2 done"));
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "child-summary"));

    // Below an epic there are stories, and an existing one can move there.
    click(&mut app, "parent");
    click(&mut app, "add-child");
    assert!(has_label(&mut app, "Work type: Story"));
    click(&mut app, "existing-child");
    assert_eq!(rows(&mut app), ["AB-2 Work item 2"]);
    type_text(&mut app, "AB-2");
    wait(&mut app);
    press(&mut app, "enter");
    wait(&mut app);
    let moved = store(&mut app, |store| store.work_item("AB-2").unwrap().unwrap());
    assert_eq!(moved.fields["parent"]["key"], "AB-9");
    assert_eq!(keys(&mut app, CHILDREN), ["AB-1", "AB-2"]);
}

/// A half-typed summary is there again after Escape and after a look somewhere else.
#[gpui_kit::test]
fn half_typed_child(cx: &mut TestAppContext) {
    let mut app = begin(cx, four());
    show(&mut app, 1);
    click(&mut app, "add-child");
    type_text(&mut app, "Paint");
    press(&mut app, "escape");
    assert!(!is_on_screen(&mut app, "child-summary"));
    show(&mut app, 2);
    show(&mut app, 1);
    click(&mut app, "add-child");
    // Pressing it again doesn't start over.
    click(&mut app, "add-child");
    press(&mut app, "end");
    type_text(&mut app, " it");
    press(&mut app, "enter");
    wait(&mut app);
    let (_, new) = new_ones(&mut app).pop().unwrap();
    assert_eq!(new.fields["summary"], "Paint it");
    press(&mut app, "escape");
    click(&mut app, "add-child");
    press(&mut app, "enter");
    assert_eq!(new_ones(&mut app).len(), 1);
}

/// What someone types isn't lost when the new one needs more than a summary.
#[gpui_kit::test]
fn child_that_needs_more(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({"parent": end(9)})),
        epic(9, json!({})),
    ];
    let mut app = begin(cx, items);
    let mut fields = story();
    fields.push(field("customfield_9", "Harbour", true, FieldKind::Text));
    store(&mut app, |store| {
        know(store, "1", fields, &May::everything())
    });
    show(&mut app, 1);
    click(&mut app, "parent");
    click(&mut app, "add-child");
    type_text(&mut app, "Paint the boat");
    press(&mut app, "enter");
    wait(&mut app);
    assert!(dialog(&mut app));
    assert!(new_ones(&mut app).is_empty());
    let shell = app.shell();
    let form = app.cx.read(|cx| shell.read(cx).creating.clone());
    assert!(form.is_some());
}

/// An epic with this many stories, open in the panel. Number 1 is the epic.
fn with_children(cx: &mut TestAppContext, count: u64) -> TestApp<'_> {
    let mut items = vec![epic(1, json!({}))];
    items.extend((2..2 + count).map(|id| {
        let mut fields = person("kim", "Kim");
        fields["parent"] = end(1);
        fields["priority"] = json!({"id": (1 + id % 2).to_string(), "name": "x"});
        fields["timeoriginalestimate"] = json!(3600 * id);
        item(id, TO_DO, fields)
    }));
    let mut app = begin(cx, items);
    show(&mut app, 2);
    click(&mut app, "parent");
    app.window(|_, _| {});
    app
}

#[gpui_kit::test]
fn child_table(cx: &mut TestAppContext) {
    let mut app = with_children(cx, 7);
    assert_eq!(
        keys(&mut app, CHILDREN),
        ["AB-2", "AB-3", "AB-4", "AB-5", "AB-6"]
    );
    click_label(&mut app, "Show all 7");
    assert_eq!(keys(&mut app, CHILDREN).len(), 7);

    // Sorted by priority, then resized. Both are there the next time.
    let children = table(&mut app, CHILDREN);
    let widths = [300., 90., 52., 112.].map(px).to_vec();
    children.update(app.cx, |table, cx| {
        table.sort(Some(("priority".into(), false)), cx);
        table.state_widths(widths, cx);
    });
    app.settle();
    let sorted = ["AB-2", "AB-4", "AB-6", "AB-8", "AB-3", "AB-5", "AB-7"];
    assert_eq!(keys(&mut app, CHILDREN), sorted);

    click(&mut app, "child-columns");
    click_label(&mut app, "Choose columns…");
    wait(&mut app);
    for name in ["Status", "fixVersion"] {
        type_text(&mut app, name);
        press(&mut app, "enter");
    }
    // Enter without a text means that it's done.
    press(&mut app, "enter");
    wait(&mut app);
    let now = columns(&mut app, CHILDREN);
    assert_eq!(now, ["summary", "priority", "assignee", "fixVersions"]);

    // Another epic of this space has the same table.
    show(&mut app, 2);
    click(&mut app, "parent");
    app.window(|_, _| {});
    assert_eq!(columns(&mut app, CHILDREN), now);
    assert_eq!(keys(&mut app, CHILDREN), &sorted[..5]);
    let key = "app.table.children.1.10";
    let saved = store(&mut app, |store| store.setting(key).unwrap().unwrap());
    assert!(saved.contains(r#""priority":90.0"#), "{saved}");
}

/// The table is one tab stop. The arrow keys go from cell to cell, and Enter does what a click does.
#[gpui_kit::test]
fn table_by_keyboard(cx: &mut TestAppContext) {
    let mut app = with_children(cx, 3);
    store(&mut app, |store| {
        store.save_transitions(3, "0", &moves()).unwrap()
    });
    let children = table(&mut app, CHILDREN);
    // Focus counts only in the window that someone uses.
    app.window(|window, _| window.activate_window());
    press(&mut app, "tab");
    app.window(|window, cx| children.focus_handle(cx).focus(window, cx));
    app.settle();
    app.window(|_, _| {});
    // After Escape, the first arrow key goes back to a cell.
    for key in ["escape", "up", "down", "right", "right", "right", "enter"] {
        press(&mut app, key);
    }
    wait(&mut app);
    assert_eq!(rows(&mut app)[1], "Pick up, to Doing");
    press(&mut app, "down");
    press(&mut app, "enter");
    wait(&mut app);
    assert_eq!(edits(&mut app)[0].item, 3);
    // The keyboard is back in the table, at the same cell.
    for key in ["left", "left", "left", "enter"] {
        press(&mut app, key);
    }
    wait(&mut app);
    assert_eq!(opened(&mut app), "AB-3");
    app.click("back");
    app.window(|_, _| {});

    // The order can change without a mouse too, and the keyboard stays at the same work item.
    for _ in ["up", "down"] {
        click(&mut app, "child-columns");
        for key in ["down", "down", "enter"] {
            press(&mut app, key);
        }
    }
    app.window(|_, _| {});
    assert_eq!(keys(&mut app, CHILDREN), ["AB-4", "AB-3", "AB-2"]);
}

/// The relation is always the first column of the links.
#[gpui_kit::test]
fn relation_stays_first(cx: &mut TestAppContext) {
    let mut items = four();
    items[0].fields["issuelinks"] = json!([
        {"id": "70", "type": blocks(), "inwardIssue": end(2)},
        {"id": "71", "type": relates(), "outwardIssue": end(3)},
        {"id": "72", "type": blocks(), "inwardIssue": end(4)},
    ]);
    let mut app = begin(cx, items);
    show(&mut app, 1);
    // Those with the same relation are together.
    assert_eq!(keys(&mut app, LINKS), ["AB-2", "AB-4", "AB-3"]);
    let now = columns(&mut app, LINKS);
    assert_eq!(now, ["relation", "summary", "status"]);
}

#[gpui_kit::test]
fn edit_in_the_table(cx: &mut TestAppContext) {
    let mut app = with_children(cx, 3);
    let mut fields = story();
    fields.push(field(
        "priority",
        "Priority",
        false,
        choice(&["Low", "Highest"]),
    ));
    fields.push(field(
        "timeoriginalestimate",
        "Original estimate",
        false,
        FieldKind::Time,
    ));
    store(&mut app, |store| {
        store.save_transitions(3, "0", &moves()).unwrap();
        let setup = r#"{"columns":["summary","priority","assignee","status","customfield_7","timeoriginalestimate"]}"#;
        store.set_setting("app.table.children.1.10", setup).unwrap();
    });
    // Jirst has no form of a story yet, so the first click asks Jira.
    asks(&mut app, |fake| *fake.form.lock().unwrap() = Some(fields));
    // Room for all six.
    app.click("full-width");
    click(&mut app, "item-AB-2");
    click(&mut app, "parent");

    click(&mut app, "status-AB-3");
    press(&mut app, "down");
    press(&mut app, "enter");
    wait(&mut app);
    click(&mut app, "priority-AB-3");
    type_text(&mut app, "Low");
    press(&mut app, "enter");
    wait(&mut app);
    click(&mut app, "customfield_7-AB-3");
    type_text(&mut app, "5");
    press(&mut app, "enter");
    wait(&mut app);
    let all = edits(&mut app);
    assert!(all.iter().all(|it| it.item == 3), "{all:?}");
    let fields: Vec<_> = all
        .iter()
        .map(|it| match &it.change {
            Change::Status { .. } => "status",
            Change::Field { field, .. } => field,
            _ => "other",
        })
        .collect();
    assert_eq!(fields, ["status", "priority", "customfield_7"]);
    // The epic stayed open all the time.
    assert_eq!(opened(&mut app), "AB-1");
    // Time tracking isn't for a table.
    let time = "timeoriginalestimate-AB-3";
    assert!(app.window(|window, _| window.find(time).label().is_none()));

    // Closing the panel keeps what someone typed.
    click(&mut app, "customfield_7-AB-4");
    type_text(&mut app, "8");
    app.click("close-panel");
    let last = edits(&mut app).pop().unwrap();
    assert_eq!(last.item, 4);
    assert!(matches!(last.change, Change::Field { to, .. } if to == json!(8.0)));
}

#[gpui_kit::test]
fn open_from_the_table(cx: &mut TestAppContext) {
    let mut app = with_children(cx, 3);
    // It came from number 2.
    click(&mut app, "item-AB-3");
    assert_eq!(opened(&mut app), "AB-3");
    app.click("back");
    assert_eq!(opened(&mut app), "AB-1");
}

#[gpui_kit::test]
fn parent_at_the_top(cx: &mut TestAppContext) {
    let elsewhere = {
        let mut it = epic(
            20,
            json!({"project": {"id": "2", "key": "CD", "name": "Beta"}}),
        );
        (it.key, it.space_key) = ("CD-20".into(), "CD".into());
        it
    };
    let items = vec![
        item(1, TO_DO, json!({})),
        subtask(3, 1, TO_DO),
        epic(9, json!({})),
        elsewhere,
    ];
    let mut app = begin(cx, items);
    show(&mut app, 1);
    click(&mut app, "add-parent");
    // Only one level up, and also from another space.
    let mut offered = rows(&mut app);
    offered.sort();
    assert_eq!(offered, ["AB-9 Work item 9", "CD-20 Work item 20"]);
    assert!(!is_on_screen(&mut app, "remove-parent"));
    type_text(&mut app, "CD-20");
    wait(&mut app);
    press(&mut app, "enter");
    wait(&mut app);
    assert!(has_label(&mut app, "Parent CD-20 Work item 20"));

    click(&mut app, "other-parent");
    click(&mut app, "remove-parent");
    assert!(is_on_screen(&mut app, "add-parent"));
    assert!(!is_on_screen(&mut app, "parent"));

    // A sub-task always has one.
    click(&mut app, "item-AB-3");
    click(&mut app, "other-parent");
    assert!(!is_on_screen(&mut app, "remove-parent"));
}

#[gpui_kit::test]
fn whole_branch(cx: &mut TestAppContext) {
    let items = vec![
        subtask(3, 2, TO_DO),
        item(2, TO_DO, json!({"parent": end(1)})),
        epic(1, json!({})),
    ];
    let mut app = begin(cx, items);
    show(&mut app, 2);
    click(&mut app, "item-AB-3");
    let left = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.within("panel").find(id).bounds().left())
    };
    let all = ["parent-AB-1", "parent", "key"].map(|id| left(&mut app, id));
    assert!(all.is_sorted(), "{all:?}");
    click(&mut app, "parent-AB-1");
    assert_eq!(opened(&mut app), "AB-1");
    app.click("back");
    click(&mut app, "parent");
    assert_eq!(opened(&mut app), "AB-2");
}

/// Two that have each other as parent, as an old copy can have for a moment.
#[gpui_kit::test]
fn branch_in_a_circle(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({"parent": end(2)})),
        item(2, TO_DO, json!({"parent": end(1)})),
    ];
    let mut app = begin(cx, items);
    show(&mut app, 1);
    assert!(has_label(&mut app, "Parent AB-2 Work item 2"));
}

/// A link of a new work item goes along when someone discards it.
#[gpui_kit::test]
fn discarded_link(cx: &mut TestAppContext) {
    let mut app = begin(cx, four());
    let shown = end(2);
    let change = Change::Link {
        kind: blocks(),
        outward: true,
        other: LinkEnd { id: 2, shown },
    };
    with(&mut app, |shell, _, cx| assert!(shell.edit(1, change, cx)));
    assert_eq!(links_of(&mut app, 2), ["is blocked by AB-1"]);
    let edit = edits(&mut app)[0].id;
    store(&mut app, |store| store.discard_edit(edit).unwrap());
    assert!(links_of(&mut app, 2).is_empty());
}
