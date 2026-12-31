mod activity;
mod agents;
mod fields;
pub(crate) mod files;
mod layout;
mod pins;
mod writing;

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    Entity, Pixels, Role, TestAppContext, px, size,
    test::{ElementSnapshot, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    api::ApiError,
    ask::{Among, FormField, Questions, Threads},
    edits::{Person, Transition},
    history::Event,
    model::{RefKind, Reference, WorkItem},
    sync::SyncEvent,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{
        DOING, DONE, TO_DO, changed, click_label, has_label as has, is_on_screen, item, news,
        person, press, settings, start, store, subtask,
    },
    testing::TestApp,
};

type Answer<T> = Result<T, ApiError>;

/// Jira, as far as questions go. It is offline for what isn't here.
#[derive(Default)]
struct Fake {
    files: Mutex<HashMap<String, Vec<u8>>>,
    pictures: Mutex<Vec<String>>,
    threads: Mutex<Option<Threads>>,
    keys: Mutex<HashMap<String, u64>>,
    history: Mutex<Option<Vec<Event>>>,
    /// What was asked.
    asked: Mutex<Vec<String>>,
    /// The titles of pages in Confluence, by id. The panel asks for each of them.
    titles: Mutex<HashMap<String, String>>,
    asked_pages: Mutex<Vec<String>>,
}

impl Fake {
    fn note(&self, what: String) {
        self.asked.lock().unwrap().push(what);
    }

    /// What was asked since the last time.
    fn asked(&self) -> Vec<String> {
        let mut asked = std::mem::take(&mut *self.asked.lock().unwrap());
        asked.sort();
        asked
    }
}

impl Questions for Fake {
    fn page_title(&self, page: &str) -> Result<Option<String>, ApiError> {
        self.asked_pages.lock().unwrap().push(page.into());
        Ok(self.titles.lock().unwrap().get(page).cloned())
    }
    fn transitions(&self, _: u64) -> Answer<Vec<Transition>> {
        unreachable!()
    }
    fn form(&self, _: u64, _: &str) -> Answer<Vec<FormField>> {
        unreachable!()
    }
    fn assignable(&self, _: Among<'_>, _: &str) -> Answer<Vec<Person>> {
        unreachable!()
    }
    fn mentionable(&self, _: Among<'_>, _: &str) -> Answer<Vec<Person>> {
        unreachable!()
    }
    fn query(&self, _: &str, _: u32) -> Answer<Vec<u64>> {
        unreachable!()
    }
    fn query_page(&self, _: &str, _: Option<&str>) -> Answer<(Vec<u64>, Option<String>)> {
        unreachable!()
    }
    fn check(&self, _: &str) -> Answer<Vec<String>> {
        unreachable!()
    }
    fn suggestions(
        &self,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> Answer<Vec<jirst_core::query::Suggestion>> {
        unreachable!()
    }
    fn columns(&self, _: Option<&str>) -> Answer<jirst_core::query::Columns> {
        unreachable!()
    }
    fn find_key(&self, key: &str) -> Answer<Option<u64>> {
        self.note(format!("key {key}"));
        Ok(self.keys.lock().unwrap().get(key).copied())
    }
    fn pictures(&self, item: u64, comment: Option<&str>) -> Answer<Vec<String>> {
        self.note(format!("pictures {item} {comment:?}"));
        Ok(self.pictures.lock().unwrap().clone())
    }
    fn threads(&self, _: u64) -> Answer<Threads> {
        self.note("threads".into());
        self.threads
            .lock()
            .unwrap()
            .clone()
            .ok_or(ApiError::Offline)
    }
    fn history(&self, item: u64) -> Answer<Vec<Event>> {
        self.note(format!("history {item}"));
        let history = self.history.lock().unwrap();
        history.clone().ok_or(ApiError::Offline)
    }
    fn file(&self, attachment: &str, thumbnail: bool) -> Answer<Vec<u8>> {
        self.note(format!("file {attachment} {thumbnail}"));
        let files = self.files.lock().unwrap();
        files.get(attachment).cloned().ok_or(ApiError::Offline)
    }
}

fn panel(app: &mut TestApp) -> Entity<Panel> {
    let shell = app.shell();
    app.cx.read(|cx| shell.read(cx).panel().clone())
}

fn jira(app: &mut TestApp) -> Arc<Fake> {
    let fake = Arc::new(Fake::default());
    let to_ask = fake.clone();
    panel(app).update(app.cx, |panel, _| panel.questions = Some(to_ask));
    fake
}

/// The key of the work item in the panel.
fn opened(app: &mut TestApp) -> Option<String> {
    let panel = panel(app);
    app.cx
        .read(|cx| Some(panel.read(cx).open.as_ref()?.key.clone()))
}

fn find(app: &mut TestApp, label: &str) -> ElementSnapshot {
    app.window(|window, _| window.find_by_label(label))
}

fn labels(app: &mut TestApp, role: Role) -> Vec<String> {
    app.window(|window, _| {
        let all = window.find_all_by_role(role).into_iter();
        all.filter_map(|it| it.label().map(ToString::to_string))
            .collect()
    })
}

fn scroll(app: &mut TestApp) -> Pixels {
    let panel = panel(app);
    app.cx
        .read(|cx| panel.read(cx).open.as_ref().unwrap().scroll.offset().y)
}

fn scroll_to(app: &mut TestApp, y: f32) {
    let panel = panel(app);
    app.window(|_, _| {});
    app.cx.read(|cx| {
        let open = panel.read(cx).open.as_ref().unwrap();
        open.scroll.set_offset(gpui_kit::point(px(0.), px(y)));
    });
    app.window(|_, _| {});
}

/// Scrolls until this is in view.
fn reveal(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    let off = app.window(|window, _| {
        let (it, panel) = (window.find(id).bounds(), window.find("panel").bounds());
        it.center().y - panel.center().y
    });
    let y = scroll(app) - off;
    scroll_to(app, y.into());
}

fn resize(app: &mut TestApp, width: f32) {
    let window = app.handle;
    let cx = gpui_kit::VisualTestContext::from_window(window, app.cx);
    cx.simulate_resize(size(px(width), px(800.)));
    app.settle();
    app.window(|_, _| {});
}

fn doc(content: Value) -> Value {
    json!({"type": "doc", "version": 1, "content": content})
}

fn paragraph(text: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
}

fn long_text() -> Value {
    let lines = (0..80).map(|line| paragraph(&format!("Line {line}")));
    doc(lines.collect())
}

fn link(url: &str) -> Value {
    let marks = json!([{"type": "link", "attrs": {"href": url}}]);
    json!({"type": "text", "text": "here", "marks": marks})
}

fn media(id: &str, name: Option<&str>) -> Value {
    let mut attrs = json!({"id": id, "type": "file", "width": 40, "height": 30});
    if let Some(name) = name {
        attrs["alt"] = name.into();
    }
    json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": attrs}]})
}

fn file(id: &str, name: &str, kind: &str) -> Value {
    let mut file = json!({"id": id, "filename": name, "mimeType": kind, "size": 48_200,
        "created": "2026-01-05T10:00:00.000+0000"});
    if kind.starts_with("image/") {
        file["thumbnail"] = "x".into();
    }
    file
}

fn png() -> Vec<u8> {
    include_bytes!("../../assets/sample.png").to_vec()
}

/// A png of this size, as far as its first bytes tell.
fn png_of(width: u32, height: u32) -> Vec<u8> {
    let mut png = png();
    png[16..20].copy_from_slice(&width.to_be_bytes());
    png[20..24].copy_from_slice(&height.to_be_bytes());
    png
}

fn comment(id: u32, more: Value) -> Value {
    let at = "2026-01-05T10:00:00.000+0000".parse::<DateTime<Utc>>();
    let at = at.unwrap_or_else(|_| "2026-01-05T10:00:00Z".parse().unwrap());
    let at = at + TimeDelta::minutes(i64::from(id));
    let mut comment = json!({"id": id.to_string(), "author": {"displayName": "Kim"},
        "created": at.to_rfc3339(), "updated": at.to_rfc3339(),
        "body": doc(json!([paragraph(&format!("Comment {id}"))]))});
    for (field, value) in more.as_object().unwrap() {
        comment[field] = value.clone();
    }
    comment
}

fn comments(all: Vec<Value>) -> Value {
    json!({"comment": {"comments": all}})
}

/// The ids of the comments on screen, from top to bottom.
fn comment_ids(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window.find_all_by_role(Role::Article).into_iter();
        let ids = all.map(|it| it.path().last().unwrap().to_string());
        ids.map(|id| id.replace("comment-", "")).collect()
    })
}

fn newer(mut item: WorkItem) -> WorkItem {
    item.updated += TimeDelta::seconds(5);
    item
}

fn save(app: &mut TestApp, items: &[WorkItem]) {
    let ids: Vec<u64> = items.iter().map(|item| item.id).collect();
    store(app, |store| store.save_work_items(items).unwrap());
    news(app, changed(&ids));
}

#[gpui_kit::test]
fn opens_from_a_card(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, json!({})), item(2, TO_DO, json!({}))];
    let mut app = start(cx, settings("10"), items);
    let fake = jira(&mut app);
    assert!(!is_on_screen(&mut app, "panel"));
    app.click("card-AB-1");
    assert!(is_on_screen(&mut app, "panel"));
    assert_eq!(find(&mut app, "Work item AB-1").role(), Some(Role::Region));
    assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));
    app.window(|window, _| {
        assert_eq!(window.find("card-AB-1").selected(), Some(true));
        let (card, panel) = (window.find("card-AB-1"), window.find("panel"));
        assert!(card.bounds().right() < panel.bounds().left());
    });
    app.wait(REST);
    assert_eq!(fake.asked(), Vec::<String>::new());
    app.click("close-panel");
    assert!(!is_on_screen(&mut app, "panel"));
}

/// There is no sync in these tests, so nothing can be asked.
#[gpui_kit::test]
fn needs_no_connection(cx: &mut TestAppContext) {
    let mut fields = json!({
        "description": doc(json!([paragraph("The boat is late"), media("m", Some("a.png"))])),
        "attachment": [file("7", "a.png", "image/png")],
        "labels": ["harbour"],
        "status": {"id": "1", "name": "Doing", "statusCategory": {"key": "indeterminate"}},
    });
    fields["comment"] = comments(vec![comment(1, json!({}))])["comment"].clone();
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    app.click("card-AB-1");
    app.wait(REST);
    for label in [
        "Status: Doing",
        "labels",
        "assignee: Unassigned",
        "a.png",
        "Comment by Kim",
    ] {
        assert!(has(&mut app, label), "{label}");
    }
    let panel = panel(&mut app);
    let missing = app.cx.read(|cx| {
        let pictures = panel.read(cx).open.as_ref().unwrap().pictures.clone();
        let picture = pictures.borrow().file("7", false);
        matches!(picture, rich_text::Picture::Missing(why) if why.contains("needs a connection"))
    });
    assert!(missing);
    // It comes by itself when there is one.
    let fake = jira(&mut app);
    fake.files.lock().unwrap().insert("7".into(), png());
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.wait(REST);
    assert_eq!(fake.asked(), ["file 7 false", "file 7 true"]);
}

#[gpui_kit::test]
fn follows_the_store(cx: &mut TestAppContext) {
    let fields = json!({"description": long_text()});
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields.clone())]);
    app.click("card-AB-1");
    scroll_to(&mut app, -300.);
    let mut fields = fields;
    fields["summary"] = "Another summary".into();
    save(&mut app, &[newer(item(1, TO_DO, fields))]);
    assert!(has(&mut app, "Another summary"));
    assert_eq!(scroll(&mut app), px(-300.));
    // It moved to another space.
    let mut moved = newer(newer(item(1, TO_DO, json!({}))));
    moved.key = "CD-9".into();
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    let keys = vec!["CD-9".to_string()];
    news(&mut app, SyncEvent::WorkItemsChanged { keys });
    assert_eq!(opened(&mut app).as_deref(), Some("CD-9"));
}

#[gpui_kit::test]
fn size_is_remembered(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    let sidebar = |app: &mut TestApp| {
        app.window(|_, _| {});
        app.window(|window, _| window.find("boards").bounds().size.width)
    };
    let was = sidebar(&mut app);
    app.click("card-AB-1");
    // Only the board makes room.
    assert_eq!(sidebar(&mut app), was);
    let width = |app: &mut TestApp| {
        app.window(|_, _| {});
        app.window(|window, _| window.find("panel").bounds().size.width)
    };
    assert_eq!(width(&mut app), px(400.));
    // The handle is on the left edge.
    let edge = app.window(|window, _| {
        let panel = window.find("panel").bounds();
        gpui_kit::point(panel.left(), panel.center().y)
    });
    let handle = app.handle;
    let mut mouse = gpui_kit::VisualTestContext::from_window(handle, app.cx);
    let none = gpui_kit::Modifiers::default();
    mouse.simulate_mouse_down(edge, gpui_kit::MouseButton::Left, none);
    for x in [10., 60., 100.] {
        let to = edge - gpui_kit::point(px(x), px(0.));
        mouse.simulate_mouse_move(to, gpui_kit::MouseButton::Left, none);
    }
    let to = edge - gpui_kit::point(px(100.), px(0.));
    mouse.simulate_mouse_up(to, gpui_kit::MouseButton::Left, none);
    app.settle();
    let wider = width(&mut app);
    assert!((wider - px(500.)).abs() < px(6.), "{wider:?}");
    app.restart();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.click("card-AB-1");
    let now = width(&mut app);
    assert!((now - wider).abs() < px(1.), "{now:?} {wider:?}");

    app.click("full-width");
    assert!(!is_on_screen(&mut app, "card-AB-1"));
    assert!(width(&mut app) > px(900.));
    app.restart();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.click("card-AB-1");
    assert!(!is_on_screen(&mut app, "card-AB-1"));
    app.click("full-width");
    assert!(is_on_screen(&mut app, "card-AB-1"));

    // Too narrow for both.
    resize(&mut app, 880.);
    assert!(!is_on_screen(&mut app, "card-AB-1"));
    assert!(is_on_screen(&mut app, "panel"));
    app.click("close-panel");
    assert!(is_on_screen(&mut app, "card-AB-1"));
}

#[gpui_kit::test]
fn details_beside_the_text(cx: &mut TestAppContext) {
    let fields = json!({"description": long_text()});
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    app.click("card-AB-1");
    let places = |app: &mut TestApp| {
        app.window(|window, _| {
            let top = |label| window.find_by_label(label).bounds();
            (top("Description"), top("Details"))
        })
    };
    let (text, details) = places(&mut app);
    assert!(details.top() > text.bottom() && details.left() == text.left());
    app.click("full-width");
    let (text, details) = places(&mut app);
    assert!(details.top() < text.bottom() && details.left() > text.right());
}

#[gpui_kit::test]
fn goes_deeper_and_back(cx: &mut TestAppContext) {
    let site = "https://example.atlassian.net";
    let text = json!([
        {"type": "paragraph", "content": [link(&format!("{site}/browse/AB-3"))]},
        {"type": "paragraph", "content": [{"type": "text", "text": "x"}]},
    ]);
    let mut text = doc(text);
    let lines = long_text()["content"].as_array().unwrap().clone();
    text["content"].as_array_mut().unwrap().extend(lines);
    let linked = json!([{"type": {"outward": "blocks"},
        "outwardIssue": {"id": "4", "key": "AB-4", "fields": {"summary": "Old"}}}]);
    let items = vec![
        item(1, TO_DO, json!({"description": text, "issuelinks": linked})),
        subtask(2, 1, TO_DO),
        item(3, DOING, json!({})),
        item(4, DOING, json!({})),
    ];
    let mut app = start(cx, settings("10"), items);
    app.click("card-AB-1");
    assert!(!is_on_screen(&mut app, "back"));
    // A link in the text.
    click_label(&mut app, "here");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-3"));
    assert_eq!(app.cx.opened_url(), None);
    app.click("back");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));

    // A child item, and its parent from there.
    reveal(&mut app, "item-AB-2");
    let was = scroll(&mut app);
    app.click("item-AB-2");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-2"));
    assert_eq!(scroll(&mut app), px(0.));
    app.click("parent");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));
    assert_eq!(scroll(&mut app), px(0.));
    // A linked one.
    reveal(&mut app, "item-AB-4");
    app.click("item-AB-4");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-4"));
    app.click("back");
    press(&mut app, "alt-left");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-2"));
    app.click("back");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));
    app.window(|_, _| {});
    assert_eq!(scroll(&mut app), was);
    assert!(!is_on_screen(&mut app, "back"));
}

#[gpui_kit::test]
fn item_is_gone(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    app.click("card-AB-1");
    store(&mut app, |store| store.remove_work_items(&[1]).unwrap());
    news(&mut app, changed(&[1]));
    app.click("close-gone");
    assert!(!is_on_screen(&mut app, "panel"));
}

#[gpui_kit::test]
fn not_copied(cx: &mut TestAppContext) {
    let end = |key: &str| {
        let status = json!({"name": "Klaar", "statusCategory": {"key": "done"}});
        json!({"id": "99", "key": key, "fields": {"summary": "Elsewhere", "status": status}})
    };
    let kind = json!({"inward": "is blocked by", "outward": "blocks"});
    let links = json!([{"type": kind, "inwardIssue": end("CD-7")},
        {"type": kind, "inwardIssue": end("OLD-1")}]);
    let items = vec![
        item(1, TO_DO, json!({"issuelinks": links})),
        item(2, TO_DO, json!({})),
    ];
    let mut app = start(cx, settings("10"), items);
    app.click("card-AB-1");
    assert!(has(&mut app, "CD-7 Elsewhere"));
    // Without a connection.
    app.click("item-CD-7");
    let page = "https://example.atlassian.net/browse/CD-7";
    assert_eq!(app.cx.opened_url().as_deref(), Some(page));
    assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));
    // It has another key now.
    let fake = jira(&mut app);
    fake.keys.lock().unwrap().insert("OLD-1".into(), 2);
    app.click("item-OLD-1");
    assert_eq!(fake.asked(), ["key OLD-1"]);
    assert_eq!(opened(&mut app).as_deref(), Some("AB-2"));
}

#[gpui_kit::test]
fn child_items(cx: &mut TestAppContext) {
    let mut items = vec![item(
        1,
        TO_DO,
        json!({"issuetype": {"id": "10", "name": "Epic"}}),
    )];
    let parent = json!({"id": "1", "key": "AB-1"});
    items.extend((2..=6).map(|id| {
        let status = if id < 4 { DONE } else { DOING };
        let mut fields = person("k", "Kim");
        fields["parent"] = parent.clone();
        item(id, status, fields)
    }));
    items.push(item(7, TO_DO, json!({})));
    let mut app = start(cx, settings("10"), items);
    // Epics aren't cards here, but a child knows it.
    app.click("card-AB-4");
    app.click("parent");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));
    assert!(has(&mut app, "2 of 5 done"));
    assert!(has(&mut app, "AB-2 Work item 2"));
    assert!(!is_on_screen(&mut app, "item-AB-7"));
    // A change of a child shows too.
    let mut fields = person("k", "Kim");
    fields["parent"] = parent;
    save(&mut app, &[newer(item(4, DONE, fields))]);
    assert!(has(&mut app, "3 of 5 done"));
}

#[gpui_kit::test]
fn links_by_kind(cx: &mut TestAppContext) {
    let blocks = json!({"inward": "is blocked by", "outward": "blocks"});
    let relates = json!({"inward": "relates to", "outward": "relates to"});
    let end = |id: u64| json!({"id": id.to_string(), "key": format!("AB-{id}"), "fields": {}});
    let links = json!([
        {"type": blocks, "inwardIssue": end(2)},
        {"type": relates, "outwardIssue": end(3)},
        {"type": blocks, "outwardIssue": end(4)},
        {"type": blocks, "inwardIssue": end(5)},
    ]);
    let mut items = vec![item(1, TO_DO, json!({"issuelinks": links}))];
    items.extend((2..=5).map(|id| item(id, TO_DO, json!({}))));
    let mut app = start(cx, settings("10"), items);
    app.click("card-AB-1");
    let panel = panel(&mut app);
    let keys = app.cx.read(|cx| {
        let table = panel.read(cx).table("Linked").unwrap();
        table.read(cx).keys(cx)
    });
    assert_eq!(keys, ["AB-2", "AB-5", "AB-3", "AB-4"]);
}

#[gpui_kit::test]
fn pictures(cx: &mut TestAppContext) {
    let named = doc(json!([media("m1", Some("a.png"))]));
    let twice = doc(json!([media("m2", Some("b.png")), media("m3", None)]));
    let files = json!([
        file("7", "a.png", "image/png"),
        file("8", "b.png", "image/png"),
        file("9", "b.png", "image/png"),
    ]);
    let items = vec![
        item(1, TO_DO, json!({"description": named, "attachment": files})),
        item(2, TO_DO, json!({"description": twice, "attachment": files})),
    ];
    let mut app = start(cx, settings("10"), items);
    let fake = jira(&mut app);
    for id in ["7", "8", "9"] {
        fake.files.lock().unwrap().insert(id.into(), png());
    }
    let full = |fake: &Fake| {
        let mut asked = fake.asked();
        asked.retain(|it| !it.ends_with("true"));
        asked
    };
    app.click("card-AB-1");
    // It has its room before it is there.
    let room = find(&mut app, "a.png, loading").bounds().size;
    app.wait(REST);
    assert_eq!(full(&fake), ["file 7 false"]);
    assert_eq!(room, size(px(40.), px(30.)));
    // The same one, from this computer.
    app.click("card-AB-2");
    app.wait(REST);
    // Jira gives another number of them.
    assert_eq!(full(&fake), ["pictures 2 None"]);
    app.click("card-AB-1");
    app.wait(REST);
    assert_eq!(full(&fake), Vec::<String>::new());
    *fake.pictures.lock().unwrap() = vec!["9".into(), "8".into()];
    app.click("card-AB-2");
    app.wait(REST);
    app.wait(REST);
    let panel = panel(&mut app);
    app.cx.read(|cx| {
        let pictures = panel.read(cx).open.as_ref().unwrap().pictures.clone();
        for (id, attachment) in [("m2", "9"), ("m3", "8")] {
            let media = jirst_core::adf::Media {
                media_id: Some(id.into()),
                ..Default::default()
            };
            assert_eq!(pictures.borrow().attachment_of(id).unwrap(), attachment);
            let picture = pictures.borrow().of(&media);
            assert!(matches!(picture, rich_text::Picture::Ready(_)));
        }
    });
}

#[gpui_kit::test]
fn huge_picture(cx: &mut TestAppContext) {
    let fields = json!({"description": doc(json!([media("m", Some("a.png"))])),
        "attachment": [file("7", "a.png", "image/png")]});
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let fake = jira(&mut app);
    let huge = png_of(10_000, 6_000);
    fake.files.lock().unwrap().insert("7".into(), huge.clone());
    app.click("card-AB-1");
    app.wait(REST);
    click_label(&mut app, "Open: a.png");
    let path = app.cx.opened_path().unwrap();
    assert_eq!(std::fs::read(path).unwrap(), huge);
}

fn with_downloads(app: &mut TestApp) -> std::path::PathBuf {
    let folder = app.dir.path().join("Downloads");
    std::fs::create_dir_all(&folder).unwrap();
    let there = folder.clone();
    panel(app).update(app.cx, |panel, _| panel.downloads = Some(there));
    folder
}

fn names_in(folder: &Path) -> Vec<String> {
    let files = std::fs::read_dir(folder).unwrap();
    let names = files.map(|it| it.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

#[gpui_kit::test]
fn attachments(cx: &mut TestAppContext) {
    let files = json!([
        file("1", "a.png", "image/png"),
        file("2", "b.png", "image/png"),
        file("3", "offer.pdf", "application/pdf"),
        file("4", "setup.exe", "application/octet-stream"),
    ]);
    let items = vec![item(1, TO_DO, json!({"attachment": files}))];
    let mut app = start(cx, settings("10"), items);
    let fake = jira(&mut app);
    for id in ["1", "2", "3", "4"] {
        fake.files.lock().unwrap().insert(id.into(), png());
    }
    let folder = with_downloads(&mut app);
    app.click("card-AB-1");
    app.wait(REST);
    // Only previews, and only for pictures.
    assert_eq!(fake.asked(), ["file 1 true", "file 2 true"]);
    let about = app.window(|window, _| {
        window
            .find("attachment-3")
            .description()
            .unwrap()
            .to_string()
    });
    assert_eq!(about, "48 KB · 5 Jan 2026");

    // A picture shows large, and the arrow keys go on.
    app.click("attachment-1");
    app.wait(REST);
    assert!(is_on_screen(&mut app, "large-picture"));
    assert!(has(&mut app, "1 of 2"));
    press(&mut app, "right");
    assert!(has(&mut app, "2 of 2"));
    press(&mut app, "right");
    assert!(has(&mut app, "2 of 2"));
    press(&mut app, "left");
    assert!(has(&mut app, "1 of 2"));
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "large-picture"));
    // Escape only closed the picture.
    assert!(is_on_screen(&mut app, "panel"));
    assert_eq!(app.cx.opened_path(), None);

    app.click("attachment-3");
    app.wait(REST);
    let path = app.cx.opened_path().unwrap();
    assert_eq!(path.file_name().unwrap(), "offer.pdf");
    assert!(!path.starts_with(&folder));

    // A program is only saved.
    app.click("attachment-4");
    app.wait(REST);
    assert_eq!(app.cx.opened_path().unwrap(), path);
    assert_eq!(names_in(&folder), ["setup.exe"]);
    app.click("download-3");
    app.click("download-3");
    assert_eq!(
        names_in(&folder),
        ["offer (1).pdf", "offer.pdf", "setup.exe"]
    );
    app.window(|window, _| {
        let said = window
            .find("attachment-3")
            .description()
            .unwrap()
            .to_string();
        assert_eq!(said, "Saved in Downloads as offer (1).pdf");
    });
}

/// Jira can call anything a picture.
#[gpui_kit::test]
fn program_as_picture(cx: &mut TestAppContext) {
    let fields = json!({"attachment": [file("1", "invoice.exe", "image/png")]});
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let folder = with_downloads(&mut app);
    let fake = jira(&mut app);
    fake.files
        .lock()
        .unwrap()
        .insert("1".into(), b"MZ".to_vec());
    app.click("card-AB-1");
    app.click("attachment-1");
    app.wait(REST);
    app.click("open-large");
    app.wait(REST);
    assert_eq!(app.cx.opened_path(), None);
    assert_eq!(names_in(&folder), ["invoice.exe"]);
}

/// A change of the work item doesn't stop what is on its way, and doesn't ask for it twice.
#[gpui_kit::test]
fn changes_while_loading(cx: &mut TestAppContext) {
    let mut fields = comments(vec![comment(1, json!({})), comment(2, json!({}))]);
    fields["attachment"] = json!([file("1", "a.png", "image/png")]);
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let fake = jira(&mut app);
    *fake.threads.lock().unwrap() = Some(Threads::new());
    fake.files.lock().unwrap().insert("1".into(), png());
    app.click("card-AB-1");
    app.click("attachment-1");
    news(&mut app, changed(&[1]));
    app.wait(REST);
    assert!(is_on_screen(&mut app, "large-picture"));
    assert_eq!(fake.asked(), ["file 1 false", "file 1 true", "threads"]);
}

#[gpui_kit::test]
fn gone_behind_a_picture(cx: &mut TestAppContext) {
    let all = json!([
        file("1", "a.png", "image/png"),
        file("2", "b.png", "image/png")
    ]);
    let fields = json!({"attachment": all});
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    app.click("card-AB-1");
    app.click("attachment-1");
    store(&mut app, |store| store.remove_work_items(&[1]).unwrap());
    news(&mut app, changed(&[1]));
    assert!(!has(&mut app, "Getting this picture…"));
    assert!(has(&mut app, "This work item is gone"));
}

/// What Jira doesn't have is asked for once, until someone wants to try again.
#[gpui_kit::test]
fn missing_for_good(cx: &mut TestAppContext) {
    let fields = json!({"description": doc(json!([media("x", None)]))});
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let fake = jira(&mut app);
    app.click("card-AB-1");
    app.wait(REST);
    assert_eq!(fake.asked(), ["pictures 1 None"]);
    news(&mut app, changed(&[1]));
    app.wait(REST);
    assert_eq!(fake.asked(), Vec::<String>::new());
}

#[gpui_kit::test]
fn download_fails(cx: &mut TestAppContext) {
    let fields = json!({"attachment": [file("3", "offer.pdf", "application/pdf")]});
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let folder = with_downloads(&mut app);
    app.click("card-AB-1");
    app.click("download-3");
    app.window(|window, _| {
        let said = window
            .find("attachment-3")
            .description()
            .unwrap()
            .to_string();
        assert_eq!(said, "This file needs a connection");
    });
    let fake = jira(&mut app);
    fake.files.lock().unwrap().insert("3".into(), png());
    app.click("again-3");
    assert_eq!(names_in(&folder), ["offer.pdf"]);
    app.window(|window, _| {
        let row = window.find("attachment-3");
        assert_eq!(row.description().unwrap().to_string(), "Saved in Downloads");
    });
}

#[gpui_kit::test]
fn comments_in_order(cx: &mut TestAppContext) {
    let all = (1..=30).map(|id| comment(id, json!({})));
    let fields = comments(all.collect());
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    let fake = jira(&mut app);
    let threads = (1..=30).map(|id: u32| {
        let to = (id == 30).then(|| "1".to_string());
        (id.to_string(), to)
    });
    *fake.threads.lock().unwrap() = Some(threads.collect());
    app.click("card-AB-1");
    let ids = comment_ids(&mut app);
    assert_eq!((ids.len(), &*ids[0]), (20, "30"));
    app.wait(REST);
    // Jira said that 30 is a reply to the first one.
    let ids = comment_ids(&mut app);
    assert_eq!(ids[..3], ["1", "30", "29"]);
    let left = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).bounds().left())
    };
    assert!(left(&mut app, "comment-30") > left(&mut app, "comment-1"));
    reveal(&mut app, "more-comments");
    app.click("more-comments");
    assert_eq!(comment_ids(&mut app).len(), 30);
    assert!(!is_on_screen(&mut app, "more-comments"));

    for (order, first) in [(Order::Oldest, "1"), (Order::Newest, "29")] {
        panel(&mut app).update(app.cx, |panel, cx| panel.set_order(order, cx));
        assert_eq!(comment_ids(&mut app)[0], first);
    }
    app.restart();
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.click("card-AB-1");
    // Without asking again.
    assert_eq!(comment_ids(&mut app)[0], "29");
    assert!(!is_on_screen(&mut app, "no-replies"));
}

#[gpui_kit::test]
fn replies_without_a_connection(cx: &mut TestAppContext) {
    let fields = comments(vec![comment(1, json!({})), comment(2, json!({}))]);
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    app.click("card-AB-1");
    app.wait(REST);
    assert!(is_on_screen(&mut app, "no-replies"));
    let fake = jira(&mut app);
    *fake.threads.lock().unwrap() = Some(Threads::from([("2".into(), Some("1".into()))]));
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    app.wait(REST);
    assert_eq!(comment_ids(&mut app), ["1", "2"]);
    assert!(!is_on_screen(&mut app, "no-replies"));
}

/// Tab goes to what is below the edge, and brings it into view.
#[gpui_kit::test]
fn tab_scrolls(cx: &mut TestAppContext) {
    let all = (1..=20).map(|id| file(&id.to_string(), "a.pdf", "application/pdf"));
    let fields = json!({"description": long_text(), "attachment": all.collect::<Vec<_>>()});
    let items = vec![item(1, TO_DO, fields), subtask(2, 1, TO_DO)];
    let mut app = start(cx, settings("10"), items);
    app.click("card-AB-1");
    let is_in_view = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| {
            let (row, panel) = (window.find(id).bounds(), window.find("panel").bounds());
            row.top() >= panel.top() && row.bottom() <= panel.bottom()
        })
    };
    for id in ["attachment-20", "item-AB-2"] {
        assert!(!is_in_view(&mut app, id));
        let mut tries = 0;
        while !is_in_view(&mut app, id) {
            press(&mut app, "tab");
            tries += 1;
            assert!(tries < 100, "Tab doesn't bring {id} into view");
        }
    }
}

#[gpui_kit::test]
fn board_keeps_room(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    app.click("card-AB-1");
    panel(&mut app).update(app.cx, |panel, cx| panel.set_width(px(800.), cx));
    app.click("close-panel");
    resize(&mut app, 1000.);
    app.click("card-AB-1");
    app.window(|window, _| {
        let sidebar = window.find("panel").bounds().left() - px(280.);
        assert!(sidebar >= px(180.), "{sidebar}");
    });
    assert!(is_on_screen(&mut app, "full-width"));
    resize(&mut app, 880.);
    assert!(!is_on_screen(&mut app, "full-width"));
}

#[gpui_kit::test]
fn who_can_see_a_comment(cx: &mut TestAppContext) {
    let fields = comments(vec![
        comment(1, json!({"updated": "2026-02-01T10:00:00.000+0000"})),
        comment(
            2,
            json!({"visibility": {"type": "role", "value": "Administrators"}}),
        ),
        comment(3, json!({"jsdPublic": false})),
        comment(4, json!({"jsdPublic": true})),
    ]);
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, fields)]);
    app.click("card-AB-1");
    let notes = |app: &mut TestApp| {
        let mut notes = labels(app, Role::Note);
        notes.sort();
        notes
    };
    assert_eq!(notes(&mut app), ["Only Administrators can see this"]);
    assert!(has(&mut app, "Edited"));
    let service = Reference {
        kind: RefKind::Space,
        id: "1".into(),
        name: "Alpha".into(),
        json: json!({"id": "1", "key": "AB", "projectTypeKey": "service_desk"}),
    };
    store(&mut app, |store| {
        store
            .replace_references(RefKind::Space, &[service])
            .unwrap()
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    app.wait(REST);
    let expected = [
        "Internal note",
        "Only Administrators can see this",
        "Reply to customer",
        "Reply to customer",
        "Reply to customer",
    ];
    assert_eq!(notes(&mut app), expected);
}

#[gpui_kit::test]
fn panel_follows_selection(cx: &mut TestAppContext) {
    let items = (1..=3).map(|id| item(id, TO_DO, json!({"description": long_text()})));
    let mut app = start(cx, settings("10"), items.collect());
    press(&mut app, "j");
    assert_eq!(opened(&mut app), None);
    press(&mut app, "enter");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));
    // The keyboard is in the panel, where the arrow keys scroll.
    press(&mut app, "down");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-1"));
    assert!(scroll(&mut app) < px(0.));
    press(&mut app, "j");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-2"));
    press(&mut app, "down");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-3"));
    // First the panel, then the selection.
    press(&mut app, "escape");
    assert_eq!(opened(&mut app), None);
    let is_selected = |app: &mut TestApp| {
        app.window(|window, _| window.find("card-AB-3").selected() == Some(true))
    };
    assert!(is_selected(&mut app));
    press(&mut app, "o");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-3"));
    press(&mut app, "escape");
    press(&mut app, "escape");
    assert!(!is_selected(&mut app));
}

/// The panel has the keyboard, so there is nothing to open.
#[gpui_kit::test]
fn open_key_in_the_panel(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, json!({})), subtask(2, 1, TO_DO)];
    let mut app = start(cx, settings("10"), items);
    press(&mut app, "j");
    press(&mut app, "o");
    app.click("item-AB-2");
    press(&mut app, "o");
    assert_eq!(opened(&mut app).as_deref(), Some("AB-2"));
    assert!(is_on_screen(&mut app, "back"));
}

/// Enter presses the button that the keyboard is on.
#[gpui_kit::test]
fn enter_on_a_button(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    app.click("card-AB-1");
    for _ in 0..30 {
        press(&mut app, "tab");
        if app.window(|window, _| window.find("full-width").focused() == Some(true)) {
            press(&mut app, "enter");
            assert!(!is_on_screen(&mut app, "card-AB-1"));
            return;
        }
    }
    panic!("Tab doesn't get there");
}

/// Another board has other work items.
#[gpui_kit::test]
fn closes_with_the_board(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, json!({}))]);
    app.click("card-AB-1");
    app.click("board-spaces-20");
    assert_eq!(opened(&mut app), None);
}

#[test]
fn goal_past_its_time() {
    let until = Utc::now();
    let words = |minutes| due_text(until, until + TimeDelta::minutes(minutes));
    assert_eq!(words(-1), format!("Due {}", time_text(until)));
    assert_eq!(words(1), format!("Overdue since {}", time_text(until)));
}
