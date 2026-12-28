//! Work items from the words of a page, and the links that the page gets.

use gpui_kit::{TestAppContext, point, px, test::TestWindowExt};
use jirst_core::{
    ask::FieldKind,
    edits::Change,
    forms::May,
    model::WorkItem,
    sync::SyncEvent,
    wiki::{
        WikiEvent,
        edits::{LINK_ITEMS, Why, WikiEdit, WikiState},
    },
};
use serde_json::{Value, json};

use super::page_tests::{
    choose_command, click_id, go, line, on_page, open, resize, says, settle, text, wiki, with,
};
use crate::{
    board::tests::{has_label, is_on_screen, press, store, type_text},
    create::tests::{dialog, know, may_create, new_ones, story},
    edit::tests::{edits, field},
    testing::TestApp,
};

const SITE: &str = "https://example.atlassian.net";

fn row(kind: &str, cells: &[&str]) -> Value {
    let cells = cells
        .iter()
        .map(|it| json!({"type": kind, "attrs": {}, "content": [line(it)]}));
    json!({"type": "tableRow", "content": cells.collect::<Vec<_>>()})
}

fn table(rows: usize) -> Value {
    let mut all = vec![row("tableHeader", &["What", "Who"])];
    all.extend((0..rows).map(|at| row("tableCell", &[&format!("Fix part {at}"), "Kim"])));
    json!({"type": "table", "content": all})
}

/// The long page with this in it, and a space of Jira where someone can create work items.
fn start(cx: &mut TestAppContext, blocks: Vec<Value>) -> TestApp<'_> {
    let mut app = open(cx);
    let may = May {
        link: true,
        ..may_create()
    };
    store(&mut app, |store| know(store, "1", story(), &may));
    wiki(&mut app, |store| {
        store.put_text(2, &text("Long page", blocks, 1)).unwrap();
    });
    resize(&mut app, 1400., 1400.);
    go(&mut app, 2);
    app
}

/// Selects the line with these words, with the mouse.
fn select(app: &mut TestApp, words: &str) {
    let lines = on_page(app, |page, cx| page.reader.read(cx).lines_in_view());
    let at = lines.into_iter().find(|it| it.0 == words).unwrap().1;
    app.window(|window, cx| {
        let start = at.origin + point(px(0.), px(6.));
        window.drag(start, start + point(px(300.), px(0.)), cx);
    });
    settle(app);
}

fn links(app: &mut TestApp) -> Vec<WikiEdit> {
    let all = wiki(app, |store| store.edits().unwrap()).into_iter();
    all.filter(|it| it.step == LINK_ITEMS).collect()
}

/// Jira has the new work items now, from top to bottom, with ids from 100.
fn arrive(app: &mut TestApp) {
    let new = edits(app)
        .into_iter()
        .filter(|it| matches!(it.change, Change::Create(_)));
    for (at, edit) in new.collect::<Vec<_>>().into_iter().enumerate() {
        let id = 100 + at as u64;
        let real = store(app, |store| {
            let mut real: WorkItem = store.work_item(&edit.key).unwrap().unwrap();
            (real.id, real.key) = (id, format!("AB-{id}"));
            store.make_real(edit.id, &real).unwrap();
            real
        });
        app.sync_says(SyncEvent::Created {
            was: edit.item,
            id,
            key: real.key,
        });
        settle(app);
    }
}

fn last_said(app: &mut TestApp) -> String {
    with(app, |shell, _, _| shell.last_said())
}

/// First the work item, then the link with its real key.
#[gpui_kit::test]
fn offline_both(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![line("Fix the totals"), line("Something else")]);
    select(&mut app, "Fix the totals");
    click_id(&mut app, "make-item");
    assert!(dialog(&mut app));
    // One line has no rows to choose from.
    assert!(!is_on_screen(&mut app, "for-each-row"));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(!dialog(&mut app));
    let new = new_ones(&mut app);
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].1.fields["summary"], "Fix the totals");
    let back = edits(&mut app).into_iter().any(|it| {
        matches!(&it.change, Change::WebLink { id: None, url, title }
            if title == "Long page" && url.contains("/pages/2"))
    });
    assert!(back);
    assert!(links(&mut app).is_empty());
    arrive(&mut app);
    let all = links(&mut app);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].content, 2);
    assert_eq!(all[0].item_links(), [format!("{SITE}/browse/AB-100")]);
    // The page shows it at once, and Jira's copy has nothing left to do.
    let shown = wiki(&mut app, |store| store.shown(2).unwrap().unwrap());
    assert!(shown.doc.to_string().contains("/browse/AB-100"));
    assert!(store(&mut app, |store| store.links_ready().unwrap()).is_empty());
}

#[gpui_kit::test]
fn twenty_rows(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![table(20)]);
    select(&mut app, "Fix part 3");
    click_id(&mut app, "make-item");
    // One work item until someone wants more.
    assert!(!is_on_screen(&mut app, "page-rows"));
    click_id(&mut app, "for-each-row");
    assert!(is_on_screen(&mut app, "page-rows"));
    assert!(!is_on_screen(&mut app, "edit-summary"));
    click_id(&mut app, ("page-row", 1_usize));
    click_id(&mut app, "create-item");
    let new = new_ones(&mut app);
    assert_eq!(new.len(), 19);
    let has = |words: &str| new.iter().any(|it| it.1.fields["summary"] == words);
    assert!(has("Fix part 0") && !has("Fix part 1") && has("Fix part 19"));
    arrive(&mut app);
    // One version of the page, and not nineteen.
    let all = links(&mut app);
    assert_eq!((all.len(), all[0].item_links().len()), (1, 19));
}

/// The same rows again, while the first work items wait for Jira, and after Confluence refused
/// their links.
#[gpui_kit::test]
fn not_twice(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![table(3)]);
    select(&mut app, "Fix part 0");
    click_id(&mut app, "make-item");
    click_id(&mut app, "for-each-row");
    click_id(&mut app, ("page-row", 2_usize));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    let ticks = |app: &mut TestApp| {
        select(app, "Fix part 0");
        click_id(app, "make-item");
        let shell = app.shell();
        let json = app.cx.read(|cx| {
            let form = shell.read(cx).creating.clone().unwrap();
            form.read(cx).json()
        });
        press(app, "escape");
        settle(app);
        let draft: Value = serde_json::from_str(&json).unwrap();
        let rows = draft["page"]["rows"].as_array().unwrap().iter();
        rows.map(|it| it[1] == true).collect::<Vec<_>>()
    };
    assert_eq!(ticks(&mut app), [false, false, true]);
    arrive(&mut app);
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(2, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    assert_eq!(ticks(&mut app), [false, false, true]);
}

/// With "Create another", the message is about the row and not about the selected words.
#[gpui_kit::test]
fn names_the_row(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![table(2)]);
    select(&mut app, "Fix part 0");
    click_id(&mut app, "make-item");
    click_id(&mut app, "for-each-row");
    click_id(&mut app, ("page-row", 0_usize));
    click_id(&mut app, "another");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    let made = app.window(|window, _| {
        let made = window.find("made");
        made.label().unwrap().to_string()
    });
    assert!(made.starts_with("Created 'Fix part 1'"), "{made}");
}

/// Ticks are work too, so Escape keeps them.
#[gpui_kit::test]
fn ticks_stay(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![table(3)]);
    select(&mut app, "Fix part 1");
    click_id(&mut app, "make-item");
    click_id(&mut app, "for-each-row");
    click_id(&mut app, ("page-row", 1_usize));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!dialog(&mut app) && is_on_screen(&mut app, "new-item-bar"));
    let kept = store(&mut app, |store| store.setting("app.create").unwrap());
    let kept: Value = serde_json::from_str(&kept.unwrap()).unwrap();
    assert_eq!(kept["page"]["is_each"], true);
    let ticks = kept["page"]["rows"].as_array().unwrap().iter();
    let ticks: Vec<_> = ticks.map(|it| it[1] == true).collect();
    assert_eq!(ticks, [true, false, true]);
    // The dialog that comes back makes the same ones.
    app.click("open-new");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(new_ones(&mut app).len(), 2);
}

#[gpui_kit::test]
fn required_fields(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![table(2)]);
    let mut fields = story();
    fields.push(field("customfield_9", "Reason", true, FieldKind::Text));
    let may = may_create();
    store(&mut app, |store| know(store, "1", fields, &may));
    select(&mut app, "Fix part 0");
    click_id(&mut app, "make-item");
    click_id(&mut app, "for-each-row");
    press(&mut app, "secondary-enter");
    // Nothing is made until it is there, and then all have it.
    assert!(dialog(&mut app) && new_ones(&mut app).is_empty());
    type_text(&mut app, "Audit");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    let new = new_ones(&mut app);
    assert_eq!(new.len(), 2);
    assert!(new.iter().all(|it| it.1.fields["customfield_9"] == "Audit"));
    // Who can't link work items gives them no link to the page.
    let is_web = |it: &jirst_core::edits::Edit| matches!(it.change, Change::WebLink { .. });
    assert!(!edits(&mut app).iter().any(is_web));
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![table(2), line("Loose words")]);
    select(&mut app, "Loose words");
    // On a Mac, a debug build of GPUI has these keys for itself. A release doesn't.
    match cfg!(target_os = "macos") {
        true => choose_command(&mut app, "Create a work item from"),
        false => press(&mut app, "secondary-alt-i"),
    }
    settle(&mut app);
    assert!(dialog(&mut app));
    type_text(&mut app, " here");
    press(&mut app, "escape");
    settle(&mut app);
    // What was in it is in the bar, and another one has to wait for that.
    select(&mut app, "Loose words");
    click_id(&mut app, "make-item");
    assert!(last_said(&mut app).starts_with("Finish or discard"));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(new_ones(&mut app).len(), 1);
    select(&mut app, "Fix part 1");
    choose_command(&mut app, "Create a work item from");
    settle(&mut app);
    assert!(dialog(&mut app));
}

/// The work item is there and its link isn't, and that is said with a way to take it along.
#[gpui_kit::test]
fn no_right_on_the_page(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![line("Fix the totals")]);
    select(&mut app, "Fix the totals");
    click_id(&mut app, "make-item");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    arrive(&mut app);
    wiki(&mut app, |store| {
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(2, &refused, None).unwrap();
    });
    says(&mut app, WikiEvent::Edits);
    let id = links(&mut app)[0].id as u64;
    let said = app.window(|window, _| {
        let line = window.find(("refused", id));
        line.label().unwrap().to_string()
    });
    assert!(
        said.starts_with("AB-100 is in Jira, but its link isn't on this page"),
        "{said}"
    );
    click_id(&mut app, ("copy-links", id));
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert_eq!(copied.as_deref(), Some(&*format!("{SITE}/browse/AB-100")));
}

/// A page that a work item links to has the title of now, with who and when, and opens beside it.
#[gpui_kit::test]
fn page_of_a_work_item(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![line("Words")]);
    let url = format!("{SITE}/wiki/spaces/HR/pages/2/Old+title");
    let link = json!({"id": 5, "object": {"url": url, "title": "Page"}});
    store(&mut app, |store| {
        store.save_web_links(3, &[link]).unwrap();
    });
    super::page_tests::follow(
        &mut app,
        &format!("{SITE}/browse/AB-3"),
        super::links::How::Here,
    );
    settle(&mut app);
    let label = app.window(|window, _| {
        let link = window.find("web-link-5");
        link.label().unwrap().to_string()
    });
    assert!(label.starts_with("Long page, Kim, "), "{label}");
    // A file on its way says nothing about pages, so nothing is read again.
    let known = |app: &mut TestApp| with(app, |shell, _, cx| shell.panel.read(cx).known_pages());
    let edit = 1;
    says(&mut app, WikiEvent::Uploading { edit, percent: 5 });
    assert_eq!(known(&mut app), 1);
    click_id(&mut app, "web-link-5");
    assert_eq!(super::page_tests::side(&mut app), Some(2));
    assert_eq!(app.cx.opened_url(), None);
    assert!(!has_label(&mut app, "Page, opens in the browser"));
}

/// Beside a screen of Jira there is no place for a page, so it opens on the main screen. It once
/// closed the work item and showed nothing.
#[gpui_kit::test]
fn page_of_a_work_item_in_jira(cx: &mut TestAppContext) {
    let mut app = start(cx, vec![line("Words")]);
    let url = format!("{SITE}/wiki/spaces/HR/pages/2/Old+title");
    let link = json!({"id": 5, "object": {"url": url, "title": "Page"}});
    store(&mut app, |store| {
        store.save_web_links(3, &[link]).unwrap();
    });
    app.click("side-jira");
    settle(&mut app);
    for how in [super::links::How::Side, super::links::How::Behind] {
        with(&mut app, |shell, window, cx| {
            shell.show_in_panel(3, window, cx)
        });
        settle(&mut app);
        if how == super::links::How::Side {
            click_id(&mut app, "web-link-5");
        } else {
            super::page_tests::follow(&mut app, &url, how);
        }
        settle(&mut app);
        assert_eq!(super::page_tests::main(&mut app), Some(2));
        assert_eq!(super::page_tests::side(&mut app), None);
        // The way back is the usual one.
        with(&mut app, |shell, window, cx| shell.back(window, cx));
        settle(&mut app);
        assert!(with(&mut app, |shell, _, _| shell.screens.wiki().is_none()));
    }
}
