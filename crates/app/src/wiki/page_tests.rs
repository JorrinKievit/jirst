//! Content on the screen, its links and the side panel.

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    Context, TestAppContext, Window, point, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::{
    sync::SyncEvent,
    wiki::{
        About, Asked, Comment, Content, Extras, Kind, Life, PageStatus, Space, Store, Text,
        Version, WikiCommand, WikiEvent, WikiSync,
    },
};
use serde_json::{Value, json};

use super::{
    links::{How, Link},
    page::{PageView, Where},
    screens::WikiScreen,
};
use crate::{
    board::tests::{
        TO_DO, click_label, has_label, is_on_screen, item, press, settings, start, store,
    },
    screens::Screen,
    shell::Shell,
    testing::TestApp,
};

pub(super) const SITE: &str = "https://example.atlassian.net";
const OTHER: &str = "https://elsewhere.example/page";

pub(super) fn at(minutes: i64) -> DateTime<Utc> {
    let start = DateTime::parse_from_rfc3339("2026-12-01T09:00:00Z").unwrap();
    start.to_utc() + TimeDelta::minutes(minutes)
}

pub(super) fn version(number: u64) -> Version {
    Version {
        number,
        at: at(number as i64),
    }
}

pub(super) fn content(id: u64, title: &str) -> Content {
    Content {
        id,
        kind: Kind::Page,
        space: 7,
        parent: Some(1),
        position: Some(id as i64),
        title: title.into(),
        status: Life::Current,
        version: Some(version(1)),
        live: false,
        made: Some(at(0)),
        made_by: Some("kim".into()),
        owner: Some("kim".into()),
        changed_by: Some("kim".into()),
        extras: None,
        limits: None,
        contributed: None,
        operations: None,
    }
}

pub(super) fn line(words: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words}]})
}

pub(super) fn heading(words: &str) -> Value {
    json!({"type": "heading", "attrs": {"level": 2},
        "content": [{"type": "text", "text": words}]})
}

fn link(words: &str, url: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": words,
        "marks": [{"type": "link", "attrs": {"href": url}}]}]})
}

pub(super) fn text(title: &str, content: Vec<Value>, number: u64) -> Text {
    Text {
        title: title.into(),
        doc: json!({"type": "doc", "version": 1, "content": content}),
        version: Some(version(number)),
    }
}

/// Lines that say which one they are, so that a place in the page can be recognised.
pub(super) fn long(count: usize) -> Vec<Value> {
    (0..count).map(|at| line(&format!("Line {at}"))).collect()
}

pub(super) fn wiki<R>(app: &mut TestApp, act: impl FnOnce(&mut Store) -> R) -> R {
    let shell = app.shell();
    let session = app.cx.read(|cx| shell.read(cx).session().clone());
    let mut store = Store::open(&session.wiki_path(), &session.db_key).unwrap();
    act(&mut store)
}

pub(super) fn says(app: &mut TestApp, event: WikiEvent) {
    app.sync_says(SyncEvent::Wiki(event));
}

/// Work items 1 to 5, and a space with an overview (1), a long page (2), one with links (3) and a page
/// below the long one (4).
pub(super) fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=5).map(|id| item(id, TO_DO, json!({})));
    let mut app = start(cx, settings("10"), items.collect());
    fill(&mut app);
    app
}

fn fill(app: &mut TestApp) {
    store(app, |store| {
        store.set_setting("site.confluence", "true").unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    wiki(app, |store| {
        let space = Space {
            id: 7,
            key: "HR".into(),
            name: "People".into(),
            personal: false,
            archived: false,
            description: String::new(),
            home: Some(1),
            categories: None,
            starred: None,
            operations: None,
        };
        store.put_spaces(&[space]).unwrap();
        store
            .put_people(&[("kim".into(), "Kim".into()), ("sam".into(), "Sam".into())])
            .unwrap();
        let home = Content {
            parent: None,
            ..content(1, "People overview")
        };
        let below = Content {
            parent: Some(2),
            ..content(4, "Below it")
        };
        let all = [home, content(2, "Long page"), content(3, "Links"), below];
        store.put_content(&all).unwrap();
        let links = vec![
            link(
                "To the long page",
                &format!("{SITE}/wiki/spaces/HR/pages/2/Long"),
            ),
            link("Work", &format!("{SITE}/browse/AB-3")),
            link("Elsewhere", OTHER),
            link("https://bank.example", OTHER),
            link("Down here", "#Far-away"),
        ];
        let links = [links, long(60), vec![heading("Far away")], long(40)].concat();
        store
            .put_text(1, &text("People overview", vec![], 1))
            .unwrap();
        store.put_text(2, &text("Long page", long(80), 1)).unwrap();
        store.put_text(3, &text("Links", links, 1)).unwrap();
        store
            .put_text(4, &text("Below it", vec![line("Short")], 1))
            .unwrap();
    });
}

pub(super) fn with<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
) -> R {
    let shell = app.shell();
    let done = app.window(|window, cx| shell.update(cx, |shell, cx| act(shell, window, cx)));
    settle(app);
    done
}

/// Scrolling to a place takes a few frames.
pub(super) fn settle(app: &mut TestApp) {
    app.settle();
    for _ in 0..8 {
        app.window(|window, _| window.refresh());
        app.settle();
    }
}

pub(super) fn go(app: &mut TestApp, id: u64) {
    follow(
        app,
        &format!("{SITE}/wiki/pages/viewpage.action?pageId={id}"),
        How::Here,
    );
}

pub(super) fn follow(app: &mut TestApp, url: &str, how: How) {
    let link = Link::new(url.to_string().into(), false);
    with(app, |shell, window, cx| {
        shell.follow_link(&link, how, window, cx)
    });
}

/// The id of the page on the main screen.
pub(super) fn main(app: &mut TestApp) -> Option<u64> {
    with(app, |shell, _, cx| {
        shell.open_page().map(|it| it.read(cx).id)
    })
}

pub(super) fn side(app: &mut TestApp) -> Option<u64> {
    with(app, |shell, _, cx| {
        shell.side_page().map(|it| it.read(cx).id)
    })
}

pub(super) fn on_page<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut PageView, &mut Context<PageView>) -> R,
) -> R {
    with(app, |shell, _, cx| {
        shell
            .open_page()
            .unwrap()
            .update(cx, |page, cx| act(page, cx))
    })
}

/// The words of the block at the top of the window.
pub(super) fn top(app: &mut TestApp) -> String {
    on_page(app, |page, cx| {
        let row = page.place(cx).item_ix;
        let blocks = page.reader.read(cx).blocks().clone();
        let block = row.checked_sub(1).and_then(|at| blocks.get(at));
        block.map_or_else(String::new, |it| match it {
            jirst_core::adf::Block::Paragraph { text, .. }
            | jirst_core::adf::Block::Heading { text, .. } => match text.first() {
                Some(jirst_core::adf::Inline::Text { text, .. }) => text.clone(),
                _ => String::new(),
            },
            _ => "something else".into(),
        })
    })
}

pub(super) fn scroll_to(app: &mut TestApp, block: usize) {
    on_page(app, |page, cx| {
        let place = gpui_kit::ListOffset {
            item_ix: block + 1,
            offset_in_item: px(0.),
        };
        page.go_to_place(place, cx);
    });
}

pub(super) fn click_id(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    app.window(|window, cx| window.click(id, cx));
    settle(app);
}

pub(super) fn count(app: &mut TestApp, id: &'static str) -> usize {
    app.window(|window, _| window.find_all(id).len())
}

pub(super) fn resize(app: &mut TestApp, width: f32, height: f32) {
    let window = gpui_kit::VisualTestContext::from_window(app.handle, app.cx);
    window.simulate_resize(size(px(width), px(height)));
    settle(app);
}

fn url_opened(app: &mut TestApp) -> Option<String> {
    app.cx.opened_url()
}

#[gpui_kit::test]
fn at_once(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // There is no sync here, so nobody could have asked for anything.
    go(&mut app, 4);
    assert!(has_label(&mut app, "Below it"));
    assert!(on_page(&mut app, |page, _| page.has_loaded()));
    assert!(!is_on_screen(&mut app, "loading-text"));
    // Its parent, without the overview that the space stands for.
    assert!(is_on_screen(&mut app, ("crumb", 2_u64)));
    click_id(&mut app, ("crumb", 2_u64));
    assert_eq!(main(&mut app), Some(2));

    // One without a text says that it comes, and shows it when it does.
    wiki(&mut app, |store| {
        store.put_content(&[content(5, "No text yet")]).unwrap();
    });
    go(&mut app, 5);
    assert!(has_label(&mut app, "No text yet"));
    assert!(is_on_screen(&mut app, "loading-text"));
    says(&mut app, WikiEvent::CantOpen(5, Asked::Offline));
    assert!(!is_on_screen(&mut app, "loading-text"));
    assert!(is_on_screen(&mut app, "no-text"));
    wiki(&mut app, |store| {
        let text = text("No text yet", vec![line("Here")], 1);
        store.put_text(5, &text).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    assert!(!is_on_screen(&mut app, "no-text"));
    assert!(on_page(&mut app, |page, _| page.has_loaded()
        && page.trouble.is_none()));
}

/// Someone else publishes the long page with this text.
pub(super) fn publish(app: &mut TestApp, blocks: Vec<Value>, number: u64) {
    wiki(app, |store| {
        let new = Content {
            version: Some(version(number)),
            changed_by: Some("sam".into()),
            ..content(2, "Long page")
        };
        store.put_content(&[new]).unwrap();
        store
            .put_text(2, &text("Long page", blocks, number))
            .unwrap();
    });
    says(app, WikiEvent::Changed(vec![2]));
}

fn with_ten_above(more: &str) -> Vec<Value> {
    let above = (0..10).map(|at| line(&format!("{more} {at}")));
    above.chain(long(80)).collect()
}

#[gpui_kit::test]
fn changed_while_reading(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    // At the top it comes in quietly.
    publish(&mut app, with_ten_above("First"), 2);
    assert!(!is_on_screen(&mut app, "page-changed"));
    let blocks = |app: &mut TestApp| on_page(app, |page, cx| page.reader.read(cx).blocks().len());
    assert_eq!(blocks(&mut app), 90);

    scroll_to(&mut app, 50);
    assert_eq!(top(&mut app), "Line 40");
    let above = with_ten_above("First");
    let more = [with_ten_above("Second")[..10].to_vec(), above].concat();
    publish(&mut app, more, 3);
    assert!(is_on_screen(&mut app, "page-changed"));
    assert!(has_label(&mut app, "Sam changed this page"));
    assert_eq!((blocks(&mut app), top(&mut app)), (90, "Line 40".into()));
    app.click("show-newer");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "page-changed"));
    assert_eq!((blocks(&mut app), top(&mut app)), (100, "Line 40".into()));
    // The keyboard goes on in the page.
    press(&mut app, "down");
    assert_ne!(
        on_page(&mut app, |page, cx| page.place(cx).offset_in_item),
        px(0.)
    );
}

#[gpui_kit::test]
fn marks_come_in_quietly(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    scroll_to(&mut app, 40);
    // A comment on words: the same version with a mark.
    let mut blocks = long(80);
    blocks[60]["content"][0]["marks"] = json!([{"type": "annotation",
        "attrs": {"annotationType": "inlineComment", "id": "m1"}}]);
    wiki(&mut app, |store| {
        store.put_text(2, &text("Long page", blocks, 1)).unwrap();
        let about = About {
            mark: "m1".into(),
            words: "Line 60".into(),
            resolved: false,
            by: None,
            at: None,
        };
        let comment = |id, about| Comment {
            id,
            page: 2,
            parent: None,
            by: None,
            at: at(5),
            version: version(1),
            doc: json!({"type": "doc", "version": 1, "content": []}),
            likes: None,
            liked: None,
            about,
        };
        store
            .put_comments(&[comment(100, Some(about)), comment(101, None)])
            .unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    assert!(!is_on_screen(&mut app, "page-changed"));
    assert_eq!(top(&mut app), "Line 40");

    // A link to that comment goes to its words, and one to another to the end.
    let url = format!("{SITE}/wiki/spaces/HR/pages/2/Long?focusedCommentId=100");
    follow(&mut app, &url, How::Here);
    // With some lines above it.
    let line: usize = top(&mut app)["Line ".len()..].parse().unwrap();
    assert!((50..=60).contains(&line), "{line}");
    go(&mut app, 2);
    assert_eq!(top(&mut app), "");
    follow(&mut app, &url.replace("100", "101"), How::Here);
    assert_ne!(top(&mut app), "");
    // One that never comes says so.
    follow(&mut app, &url.replace("100", "102"), How::Here);
    app.wait(std::time::Duration::from_secs(11));
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert_eq!(said, "That comment isn't on this page");
}

#[gpui_kit::test]
fn selection_stays(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 4);
    let selected = |app: &mut TestApp| {
        on_page(app, |page, cx| {
            let selection = page.reader.read(cx).selection(cx);
            selection.map(|it| it.plain.trim().to_string())
        })
    };
    let lines = on_page(&mut app, |page, cx| page.reader.read(cx).lines_in_view());
    let words = lines.into_iter().find(|it| it.0 == "Short").unwrap().1;
    app.window(|window, cx| {
        window.drag(
            words.origin + point(px(1.), px(5.)),
            words.origin + point(px(60.), px(8.)),
            cx,
        );
    });
    settle(&mut app);
    let was = selected(&mut app);
    let all = app.window(gpui_kit::base::TextSelection::selected_text);
    assert!(was.is_some(), "{words:?} {all:?}");
    wiki(&mut app, |store| {
        let new = Content {
            version: Some(version(2)),
            ..content(4, "Below it")
        };
        store.put_content(&[new]).unwrap();
        let blocks = vec![line("Something else"), line("Short")];
        store.put_text(4, &text("Below it", blocks, 2)).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![4]));
    assert!(is_on_screen(&mut app, "page-changed"));
    assert_eq!(selected(&mut app), was);
}

#[gpui_kit::test]
fn gone(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let long = format!("{SITE}/wiki/spaces/HR/pages/2/Long");
    go(&mut app, 4);
    follow(&mut app, &long, How::Side);
    assert_eq!((main(&mut app), side(&mut app)), (Some(4), Some(2)));

    // A dead login takes nothing away, and asks to sign in.
    says(&mut app, WikiEvent::SignIn);
    assert!(has_label(&mut app, "Long page"));
    // The side panel only has room for the sign, which says the same.
    assert_eq!(count(&mut app, "page-sign-in"), 1);
    assert_eq!(count(&mut app, "page-trouble"), 2);
    says(&mut app, WikiEvent::Changed(vec![2, 4]));
    assert_eq!(count(&mut app, "page-sign-in"), 0);

    // With a live one it leaves every place where it shows.
    wiki(&mut app, |store| store.remove(&[2]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![2]));
    assert!(!has_label(&mut app, "Long page"));
    assert!(is_on_screen(&mut app, "no-text"));
    assert!(!is_on_screen(&mut app, ("crumb", 2_u64)));
    let blocks = with(&mut app, |shell, _, cx| {
        let page = shell.side_page().unwrap();
        page.read(cx).reader.read(cx).blocks().len()
    });
    assert_eq!(blocks, 0);
    // The other page goes on.
    assert!(has_label(&mut app, "Below it"));
}

#[gpui_kit::test]
fn false_link(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    click_label(&mut app, "Elsewhere");
    assert_eq!(url_opened(&mut app).as_deref(), Some(OTHER));
    app.cx.update(|cx| cx.open_url("about:blank"));
    click_label(&mut app, "https://bank.example");
    settle(&mut app);
    assert_eq!(url_opened(&mut app).as_deref(), Some("about:blank"));
    assert!(has_label(&mut app, OTHER));
    app.click("ok");
    assert_eq!(url_opened(&mut app).as_deref(), Some(OTHER));
}

#[gpui_kit::test]
fn links_in_this_window(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    // To a place on the page itself.
    click_label(&mut app, "Down here");
    settle(&mut app);
    assert_eq!(
        (main(&mut app), top(&mut app)),
        (Some(3), "Far away".into())
    );
    // Back is where it was left, and a link starts at the top.
    go(&mut app, 2);
    scroll_to(&mut app, 30);
    go(&mut app, 3);
    assert_eq!(top(&mut app), "");
    press(&mut app, "alt-left");
    settle(&mut app);
    assert_eq!((main(&mut app), top(&mut app)), (Some(2), "Line 30".into()));
    // Also when so many pages were open that its view is gone.
    wiki(&mut app, |store| {
        let more: Vec<_> = (20..32).map(|id| content(id, "More")).collect();
        store.put_content(&more).unwrap();
    });
    (20..32).for_each(|id| go(&mut app, id));
    (20..32).for_each(|_| press(&mut app, "alt-left"));
    settle(&mut app);
    assert_eq!((main(&mut app), top(&mut app)), (Some(2), "Line 30".into()));
    // A part that is gone says so.
    follow(
        &mut app,
        &format!("{SITE}/wiki/spaces/HR/pages/2/Long#nothing"),
        How::Here,
    );
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert!(said.contains("isn't on the page any more"), "{said}");
}

fn panel_item(app: &mut TestApp) -> Option<u64> {
    with(app, |shell, _, cx| shell.panel.read(cx).item())
}

/// Whether the keyboard is in the side panel.
fn in_side(app: &mut TestApp) -> bool {
    with(app, |shell, window, cx| {
        let page = shell.side_page();
        page.is_some_and(|it| it.read(cx).has_keyboard(window, cx))
    })
}

#[gpui_kit::test]
fn side_panel(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    // Tab goes to the links from the page.
    on_page(&mut app, |_, _| ());
    tab_into_page(&mut app);
    let link_focus = app.window(|window, cx| window.focused(cx));
    press(&mut app, "alt-enter");
    settle(&mut app);
    assert_eq!((main(&mut app), side(&mut app)), (Some(3), Some(2)));
    assert!(in_side(&mut app));
    // Someone drags its edge.
    with(&mut app, |shell, _, cx| {
        shell
            .panel
            .update(cx, |panel, cx| panel.set_width(px(456.), cx));
    });
    let width =
        |app: &mut TestApp| app.window(|window, _| window.find("side-page").bounds().size.width);
    let was = width(&mut app);
    press(&mut app, "escape");
    settle(&mut app);
    assert_eq!(side(&mut app), None);
    let now = app.window(|window, cx| window.focused(cx));
    assert!(link_focus.is_some() && now == link_focus);

    app.restart();
    let stored = with(&mut app, |shell, _, cx| shell.panel.read(cx).width());
    assert_eq!(stored, px(456.));
    follow(
        &mut app,
        &format!("{SITE}/wiki/spaces/HR/pages/2/Long"),
        How::Side,
    );
    assert!((width(&mut app) - px(456.)).abs() < px(2.), "{was}");
}

#[gpui_kit::test]
fn one_at_a_time(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    let long = format!("{SITE}/wiki/spaces/HR/pages/2/Long");
    let below = format!("{SITE}/wiki/spaces/HR/pages/4/Below");
    let work = format!("{SITE}/browse/AB-3");
    follow(&mut app, &long, How::Side);
    // A work item takes the place, and gives it back.
    follow(&mut app, &work, How::Here);
    assert_eq!((side(&mut app), panel_item(&mut app)), (None, Some(3)));
    // Two wait, in the order in which someone opened them.
    follow(&mut app, &below, How::Behind);
    follow(&mut app, &format!("{SITE}/browse/AB-4"), How::Behind);
    assert_eq!((side(&mut app), panel_item(&mut app)), (None, Some(3)));
    press(&mut app, "escape");
    assert_eq!((side(&mut app), panel_item(&mut app)), (Some(2), None));
    assert!(is_on_screen(&mut app, "next-in-side"));
    app.click("next-in-side");
    assert_eq!((side(&mut app), panel_item(&mut app)), (Some(4), None));
    press(&mut app, "escape");
    assert_eq!((side(&mut app), panel_item(&mut app)), (None, Some(4)));
    press(&mut app, "escape");
    assert_eq!((side(&mut app), panel_item(&mut app)), (None, None));
    assert_eq!(main(&mut app), Some(3));

    // Inside it a link goes on, with a way back of its own.
    follow(&mut app, &long, How::Side);
    with(&mut app, |shell, window, cx| {
        shell.open_content(4, None, How::Here, Where::Side, window, cx);
    });
    assert_eq!((main(&mut app), side(&mut app)), (Some(3), Some(4)));
    press(&mut app, "alt-left");
    assert_eq!((main(&mut app), side(&mut app)), (Some(3), Some(2)));
    // It can become the main screen.
    app.click("side-to-main");
    assert_eq!((main(&mut app), side(&mut app)), (Some(2), None));
    press(&mut app, "alt-left");
    assert_eq!(main(&mut app), Some(3));

    // On the side of Jira the page waits, and the panel is for work items.
    follow(&mut app, &long, How::Side);
    app.click("side-jira");
    assert!(!is_on_screen(&mut app, "side-page"));
    with(&mut app, |shell, window, cx| shell.open_item(2, window, cx));
    press(&mut app, "escape");
    assert_eq!(panel_item(&mut app), None);
    app.click("side-confluence");
    assert_eq!((main(&mut app), side(&mut app)), (Some(3), Some(2)));
}

#[gpui_kit::test]
fn without_room(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    resize(&mut app, 720., 640.);
    settle(&mut app);
    follow(
        &mut app,
        &format!("{SITE}/wiki/spaces/HR/pages/2/Long"),
        How::Side,
    );
    assert!(is_on_screen(&mut app, "side-page"));
    assert!(!is_on_screen(&mut app, "page"));
    assert!(in_side(&mut app));
    // Whoever goes elsewhere sees that.
    go(&mut app, 4);
    assert!(is_on_screen(&mut app, "page"));
    assert_eq!(side(&mut app), None);
}

#[gpui_kit::test]
fn menu_of_a_link(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    tab_into_page(&mut app);
    press(&mut app, "shift-f10");
    settle(&mut app);
    crate::board::tests::click_in_menu(&mut app, "Open in side panel");
    settle(&mut app);
    assert_eq!((main(&mut app), side(&mut app)), (Some(3), Some(2)));
}

#[gpui_kit::test]
fn old_addresses(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let kind = |id, kind| Content {
            kind,
            ..content(id, "Something")
        };
        let all = [
            kind(10, Kind::Folder),
            kind(11, Kind::Database),
            kind(12, Kind::Whiteboard),
            Content {
                made: Some("2026-12-24T10:00:00Z".parse().unwrap()),
                ..kind(13, Kind::Blog)
            },
        ];
        store.put_content(&all).unwrap();
    });
    for (path, id) in [
        ("/spaces/HR/pages/2/Long+page", 2),
        ("/pages/viewpage.action?pageId=4", 4),
        ("/display/HR/Long+page", 2),
        ("/display/hr/long+PAGE", 2),
        ("/display/HR/2026/12/24/Something", 13),
        ("/spaces/HR/blog/2026/12/24/13/Something", 13),
        ("/spaces/HR/folder/10", 10),
        ("/spaces/HR/database/11", 11),
        ("/spaces/HR/whiteboard/12", 12),
        ("/spaces/HR/overview", 1),
        ("/spaces/HR/pages/3/Links?focusedCommentId=8", 3),
        ("/spaces/HR/pages/2/Long?pageVersion=1", 2),
    ] {
        follow(&mut app, &format!("{SITE}/wiki{path}"), How::Here);
        assert_eq!(main(&mut app), Some(id), "{path}");
        assert_eq!(url_opened(&mut app), None, "{path}");
    }
    // What Jirst can't tell or show goes to the browser.
    let url = format!("{SITE}/wiki/display/HR/Nothing");
    follow(&mut app, &url, How::Here);
    assert_eq!(url_opened(&mut app), Some(url));
}

#[gpui_kit::test]
fn other_kinds_and_states(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let folder = Content {
            kind: Kind::Folder,
            ..content(10, "Folder")
        };
        let inside = Content {
            parent: Some(10),
            ..content(14, "Inside")
        };
        let archived = Content {
            status: Life::Archived,
            ..content(15, "Old")
        };
        let hidden = Content {
            parent: Some(999),
            extras: Some(Extras {
                emoji: Some("1f680".into()),
                labels: vec!["rules".into()],
                status: Some(PageStatus {
                    name: "In progress".into(),
                    colour: "#2684ff".into(),
                }),
                ..Extras::default()
            }),
            ..content(16, "Hidden parent")
        };
        store
            .put_content(&[folder, inside, archived, hidden])
            .unwrap();
        store.set_setting("sync.lists_done", "true").unwrap();
    });
    go(&mut app, 10);
    click_id(&mut app, ("below", 14_u64));
    assert_eq!(main(&mut app), Some(14));
    assert!(!is_on_screen(&mut app, "life"));
    go(&mut app, 15);
    assert!(is_on_screen(&mut app, "life"));
    go(&mut app, 16);
    assert!(is_on_screen(&mut app, "hidden-parent"));
    assert!(is_on_screen(&mut app, "page-status"));
    assert!(has_label(&mut app, "Label rules"));
    click_id(&mut app, ("label", 0_usize));
    let here = with(&mut app, |shell, _, _| {
        shell.screens.here.clone().unwrap().screen
    });
    let label = WikiScreen::Labels {
        space: Some("7".into()),
        label: Some("rules".into()),
    };
    assert_eq!(here, Screen::Wiki(label));
}

#[gpui_kit::test]
fn on_this_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let parts = ["One", "Two", "Three"].map(|it| [vec![heading(it)], long(30)].concat());
        let text = text("Links", parts.concat(), 2);
        store.put_text(3, &text).unwrap();
    });
    resize(&mut app, 1500., 800.);
    go(&mut app, 3);
    assert!(is_on_screen(&mut app, "on-this-page"));
    click_id(&mut app, ("outline", 1_usize));
    settle(&mut app);
    assert_eq!(top(&mut app), "Two");
    assert!(has_label(&mut app, "Two, you are here"));
    let chosen = |app: &mut TestApp| {
        app.window(|window, _| {
            let line = |at: usize| window.find(("outline", at)).selected();
            [line(0), line(1), line(2)].map(|it| it == Some(true))
        })
    };
    assert_eq!(chosen(&mut app), [false, true, false]);
    // With the wheel the mark goes along.
    let delta = gpui_kit::ScrollDelta::Pixels(point(px(0.), px(9000.)));
    app.window(|window, cx| window.scroll("content-3", delta, cx));
    settle(&mut app);
    assert!(!has_label(&mut app, "Two, you are here"));
    // With the keyboard too, and then reading goes on there.
    with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).outline.focus.clone().focus(window, cx);
    });
    press(&mut app, "down");
    // A screen reader hears which one Enter goes to.
    assert_eq!(chosen(&mut app), [false, false, true]);
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(top(&mut app), "Three");
    resize(&mut app, 1100., 800.);
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "on-this-page"));
    assert!(is_on_screen(&mut app, "on-this-page-button"));
}

#[gpui_kit::test]
fn remembers_visits(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    app.wait(std::time::Duration::from_secs(1));
    let mut visits = Vec::new();
    wiki(&mut app, |store| visits = store.visits().unwrap());
    assert_eq!(visits.iter().map(|it| it.0).collect::<Vec<_>>(), [2]);
}

#[gpui_kit::test]
fn pasted_in_the_palette(cx: &mut TestAppContext) {
    let mut app = open(cx);
    press(&mut app, "secondary-k");
    let url = format!("{SITE}/wiki/spaces/HR/pages/2/Long+page");
    crate::board::tests::type_text(&mut app, &url);
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(2));
    // The keyboard is in the page.
    press(&mut app, "down");
    assert_ne!(
        on_page(&mut app, |page, cx| page.place(cx).offset_in_item),
        px(0.)
    );
}

/// Presses the element with this label, with these keys down.
pub(super) fn click_with(app: &mut TestApp, label: &str, keys: gpui_kit::Modifiers) {
    use gpui_kit::test::TestEventExt;
    app.window(|window, cx| {
        let at = window.find_by_label(label).bounds().center();
        window.change_modifiers(keys, cx);
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
        window.change_modifiers(gpui_kit::Modifiers::default(), cx);
    });
    settle(app);
}

fn focus_page(app: &mut TestApp) {
    with(app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).focus(cx).focus(window, cx);
    });
}

/// Tab from the page to its first link or row, past the two people below the title.
fn tab_into_page(app: &mut TestApp) {
    focus_page(app);
    for _ in 0..3 {
        press(app, "tab");
    }
}

pub(super) fn choose_command(app: &mut TestApp, name: &str) {
    press(app, "secondary-k");
    crate::board::tests::type_text(app, name);
    press(app, "enter");
    settle(app);
}

fn page_url(id: u64) -> String {
    format!("{SITE}/wiki/pages/viewpage.action?pageId={id}")
}

#[gpui_kit::test]
fn keys_and_clicks_on_a_link(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    click_with(&mut app, "To the long page", gpui_kit::Modifiers::alt());
    assert_eq!((main(&mut app), side(&mut app)), (Some(3), Some(2)));
    let ctrl = app.cx.read(gpui_kit::Modifiers::secondary_key);
    click_with(&mut app, "Work", ctrl);
    assert_eq!((side(&mut app), panel_item(&mut app)), (Some(2), None));
    let tabs = |app: &mut TestApp| with(app, |shell, _, _| shell.screens.window.count());
    assert_eq!(tabs(&mut app), 2);
    // From the keyboard too.
    tab_into_page(&mut app);
    press(&mut app, "secondary-enter");
    assert_eq!(tabs(&mut app), 3);
    // Behind the side panel is another place. The panel of the work item says that one is left.
    follow(&mut app, &format!("{SITE}/browse/AB-3"), How::Behind);
    follow(&mut app, &page_url(2), How::Behind);
    app.click("next-in-side");
    assert_eq!(panel_item(&mut app), Some(3));
    assert!(is_on_screen(&mut app, "next-in-side"));
    app.click("next-in-side");
    assert_eq!((side(&mut app), panel_item(&mut app)), (Some(2), None));
}

#[gpui_kit::test]
fn main_screen_keeps_what_waits(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    follow(&mut app, &page_url(2), How::Side);
    follow(&mut app, &page_url(4), How::Behind);
    follow(&mut app, &format!("{SITE}/browse/AB-4"), How::Behind);
    app.click("side-to-main");
    assert_eq!((main(&mut app), side(&mut app)), (Some(2), Some(4)));
    press(&mut app, "escape");
    assert_eq!(panel_item(&mut app), Some(4));

    // Without room, the page says that they wait.
    press(&mut app, "escape");
    resize(&mut app, 720., 640.);
    follow(&mut app, &page_url(3), How::Side);
    follow(&mut app, &page_url(4), How::Behind);
    app.click("side-to-main");
    settle(&mut app);
    assert_eq!((main(&mut app), side(&mut app)), (Some(3), None));
    assert!(is_on_screen(&mut app, "page"));
    app.click("next-in-side");
    assert_eq!(side(&mut app), Some(4));
}

#[gpui_kit::test]
fn nothing_hides_what_someone_opens(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    resize(&mut app, 720., 640.);
    follow(&mut app, &page_url(2), How::Side);
    // The page that is behind it already.
    go(&mut app, 3);
    assert!(is_on_screen(&mut app, "page"));
    assert_eq!(side(&mut app), None);
    // From Jira.
    follow(&mut app, &page_url(2), How::Side);
    app.click("side-jira");
    go(&mut app, 4);
    assert_eq!((main(&mut app), side(&mut app)), (Some(4), None));
    assert!(is_on_screen(&mut app, "page"));
    // The switch only goes there and back.
    follow(&mut app, &page_url(2), How::Side);
    app.click("side-jira");
    app.click("side-confluence");
    settle(&mut app);
    assert_eq!(side(&mut app), Some(2));
}

#[gpui_kit::test]
fn commands_are_about_what_is_read(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let copied = |app: &mut TestApp| {
        choose_command(app, "Copy link to this page");
        app.cx.read_from_clipboard().unwrap().text().unwrap()
    };
    go(&mut app, 3);
    follow(&mut app, &page_url(2), How::Side);
    focus_page(&mut app);
    assert!(copied(&mut app).contains("/3/"));
    resize(&mut app, 720., 640.);
    assert!(copied(&mut app).contains("/2/"));
    resize(&mut app, 1280., 800.);
    press(&mut app, "escape");
    go(&mut app, 2);
    scroll_to(&mut app, 40);
    publish(&mut app, with_ten_above("First"), 2);
    choose_command(&mut app, "Show the new version");
    assert!(!is_on_screen(&mut app, "page-changed"));
    assert_eq!(top(&mut app), "Line 40");
    // A link can go to something that is only in the new text.
    let new = [vec![heading("New part")], long(80)].concat();
    publish(&mut app, new, 3);
    assert!(is_on_screen(&mut app, "page-changed"));
    follow(
        &mut app,
        &format!("{SITE}/wiki/spaces/HR/pages/2/Long#New-part"),
        How::Here,
    );
    assert!(!is_on_screen(&mut app, "page-changed"));
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert!(!said.contains("isn't on the page"), "{said}");
}

/// What the note above or in the place of the text says.
fn says_at(app: &mut TestApp, id: &'static str) -> String {
    app.window(|window, _| window.find(id).label().unwrap_or_default().to_string())
}

#[gpui_kit::test]
fn states(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let named = |id, status, kind| Content {
        status,
        kind,
        ..content(id, "Something")
    };
    wiki(&mut app, |store| {
        let hidden = Content {
            parent: Some(999),
            ..content(24, "Under a secret")
        };
        let all = [
            named(20, Life::Draft, Kind::Page),
            named(21, Life::Trashed, Kind::Page),
            named(22, Life::Current, Kind::Folder),
            named(23, Life::Current, Kind::Link),
            hidden,
            content(25, "Without text"),
        ];
        store.put_content(&all).unwrap();
    });
    go(&mut app, 20);
    assert!(says_at(&mut app, "life").contains("is a draft"));
    go(&mut app, 21);
    assert!(says_at(&mut app, "life").contains("in the trash"));
    // Nobody knows yet what is in a folder or above a page.
    go(&mut app, 24);
    assert!(!is_on_screen(&mut app, "hidden-parent"));
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "true").unwrap();
    });
    says(&mut app, WikiEvent::Tree(7));
    assert!(is_on_screen(&mut app, "hidden-parent"));

    go(&mut app, 23);
    assert!(says_at(&mut app, "content-says").contains("once Confluence gives it"));
    on_page(&mut app, |page, cx| {
        page.address = Some(Some("https://example.com/plan".into()));
        cx.notify();
    });
    assert_eq!(
        says_at(&mut app, "content-says"),
        "https://example.com/plan"
    );

    go(&mut app, 25);
    says(&mut app, WikiEvent::CantOpen(25, Asked::NotAllowed));
    assert!(says_at(&mut app, "no-text").contains("doesn't let you read this"));
    go(&mut app, 4);
    says(&mut app, WikiEvent::CantOpen(4, Asked::Offline));
    assert!(says_at(&mut app, "page-trouble").starts_with("Offline. This is the version of"));
    says(&mut app, WikiEvent::Changed(vec![4]));
    assert!(!is_on_screen(&mut app, "page-trouble"));
    // A copy that is broken isn't one that still comes.
    says(&mut app, WikiEvent::Unreadable { loses_drafts: true });
    go(&mut app, 25);
    assert!(!is_on_screen(&mut app, "loading-text"));
    assert!(says_at(&mut app, "no-text").contains("can't read its copy"));
}

#[gpui_kit::test]
fn folder_from_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let folder = Content {
            kind: Kind::Folder,
            ..content(30, "Folder")
        };
        let inside = (31..=40).map(|id| Content {
            parent: Some(30),
            ..content(id, "Inside")
        });
        let all: Vec<_> = inside.chain([folder]).collect();
        store.put_content(&all).unwrap();
    });
    go(&mut app, 30);
    let on = |app: &mut TestApp| {
        with(app, |shell, window, cx| {
            let page = shell.open_page().unwrap();
            page.read(cx)
                .rows
                .iter()
                .position(|it| it.1.is_focused(window))
        })
    };
    tab_into_page(&mut app);
    assert_eq!(on(&mut app), Some(0));
    press(&mut app, "down");
    press(&mut app, "down");
    assert_eq!(on(&mut app), Some(2));
    press(&mut app, "end");
    assert_eq!(on(&mut app), Some(9));
    // One stop for all of them.
    press(&mut app, "tab");
    assert_eq!(on(&mut app), None);
    press(&mut app, "shift-tab");
    assert_eq!(on(&mut app), Some(9));
    press(&mut app, "alt-enter");
    settle(&mut app);
    assert_eq!((main(&mut app), side(&mut app)), (Some(30), Some(40)));
}

#[gpui_kit::test]
fn long_outline_and_labels(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let parts = (0..60).map(|at| vec![heading(&format!("Part {at}")), line("Text")]);
        let text = text("Links", parts.flatten().collect(), 2);
        store.put_text(3, &text).unwrap();
        let labelled = Content {
            extras: Some(Extras {
                labels: vec!["long".repeat(50)],
                ..Extras::default()
            }),
            ..content(4, "Below it")
        };
        store.put_content(&[labelled]).unwrap();
    });
    resize(&mut app, 1500., 700.);
    go(&mut app, 3);
    scroll_to(&mut app, 110);
    settle(&mut app);
    let (list, here) = app.window(|window, _| {
        let mark = (0..60).find_map(|at| {
            let label = format!("Part {at}, you are here");
            window.find_all_by_label(&label).pop()
        });
        (window.find("on-this-page").bounds(), mark.unwrap().bounds())
    });
    assert!(here.top() >= list.top() && here.bottom() <= list.bottom());
    // Those out of view aren't drawn, or a page with many headings scrolls slowly.
    let has_fifth = |app: &mut TestApp| is_on_screen(app, ("outline", 5_usize));
    assert!(!has_fifth(&mut app));
    with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).outline.focus.clone().focus(window, cx);
    });
    press(&mut app, "home");
    settle(&mut app);
    assert!(has_fifth(&mut app));

    // In the narrowest panel everything keeps its place.
    with(&mut app, |shell, _, cx| {
        shell
            .panel
            .update(cx, |panel, cx| panel.set_width(px(340.), cx));
    });
    follow(&mut app, &page_url(2), How::Side);
    follow(&mut app, &page_url(1), How::Behind);
    follow(&mut app, &page_url(3), How::Behind);
    with(&mut app, |shell, window, cx| {
        shell.open_content(4, None, How::Here, Where::Side, window, cx);
    });
    says(&mut app, WikiEvent::SignIn);
    let inside = app.window(|window, _| {
        let panel = window.find("side-page").bounds();
        let all = ["close-side", "labels"].map(|id| window.find_all(id));
        let label = window.find_all(("label", 0_usize));
        let mut all = all.iter().flatten().chain(&label);
        all.all(|it| it.bounds().right() <= panel.right() + px(1.))
    });
    assert!(inside);
}

#[gpui_kit::test]
fn last_visit_counts(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let second = std::time::Duration::from_secs(1);
    for id in [3, 2, 3] {
        go(&mut app, id);
        app.wait(second);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Someone who goes on at once didn't look.
    go(&mut app, 4);
    go(&mut app, 3);
    app.wait(second);
    let mut visits = Vec::new();
    wiki(&mut app, |store| visits = store.visits().unwrap());
    assert_eq!(visits.iter().map(|it| it.0).collect::<Vec<_>>(), [3, 2]);
}

/// With a sync that only remembers what it is asked.
fn open_with_sync(
    cx: &mut TestAppContext,
) -> (
    TestApp<'_>,
    std::sync::Arc<std::sync::Mutex<Vec<WikiCommand>>>,
) {
    use jirst_core::sync::{Command, SyncHandle};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (sender, events) = std::sync::mpsc::channel();
    let asked = seen.clone();
    let start_sync: crate::StartSync = std::sync::Arc::new(move |_, events| {
        sender.send(events).unwrap();
        let asked = asked.clone();
        let wiki = WikiSync::stand_in(move |commands| {
            commands
                .iter()
                .for_each(|it| asked.lock().unwrap().push(it));
        });
        let jira =
            SyncHandle::stand_in(
                |commands| {
                    while commands.recv().is_ok_and(|it| it != Command::Stop) {}
                },
            );
        Ok(Some(jira.and_wiki(wiki)))
    });
    let mut app = TestApp::with_sync(cx, start_sync);
    *app.events.lock().unwrap() = Some(events.try_recv().unwrap());
    fill(&mut app);
    (app, seen)
}

/// The content that sync was asked for last. The commands arrive on another thread.
fn waits_for_open(seen: &std::sync::Mutex<Vec<WikiCommand>>, id: u64) {
    let start = std::time::Instant::now();
    let last = || {
        let seen = seen.lock().unwrap();
        let mut opened = seen.iter().rev();
        opened.find_map(|it| match it {
            WikiCommand::Open(id) => Some(*id),
            _ => None,
        })
    };
    while last() != Some(id) && start.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(last(), Some(id));
}

#[gpui_kit::test]
fn both_pages_are_fetched(cx: &mut TestAppContext) {
    let (mut app, seen) = open_with_sync(cx);
    go(&mut app, 3);
    waits_for_open(&seen, 3);
    follow(&mut app, &page_url(2), How::Side);
    waits_for_open(&seen, 2);
    // One that isn't in the copy comes first.
    go(&mut app, 99);
    assert_eq!((main(&mut app), side(&mut app)), (Some(99), Some(2)));
    waits_for_open(&seen, 99);
    says(&mut app, WikiEvent::Gone(vec![99]));
    waits_for_open(&seen, 2);
    // Offline: sync goes on with that one, and then with the other.
    go(&mut app, 98);
    waits_for_open(&seen, 98);
    says(&mut app, WikiEvent::CantOpen(98, Asked::Offline));
    follow(&mut app, &page_url(4), How::Side);
    waits_for_open(&seen, 4);
    says(&mut app, WikiEvent::Changed(vec![4]));
    waits_for_open(&seen, 98);
    says(&mut app, WikiEvent::Gone(vec![98]));
    waits_for_open(&seen, 4);
}

#[gpui_kit::test]
fn address_of_a_smart_link(cx: &mut TestAppContext) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut app = open(cx);
    // It isn't in the copy yet, so nobody knows that it is one.
    go(&mut app, 23);
    let count = std::sync::Arc::new(AtomicUsize::new(0));
    let asked = count.clone();
    on_page(&mut app, |page, _| {
        page.questions = Some(std::sync::Arc::new(move |id| {
            assert_eq!(id, 23);
            // The first time there is no connection.
            let is_first = asked.fetch_add(1, Ordering::Relaxed) == 0;
            (!is_first).then(|| Some("https://example.com/plan".into()))
        }));
    });
    wiki(&mut app, |store| {
        let link = Content {
            kind: Kind::Link,
            ..content(23, "Plan")
        };
        store.put_content(&[link]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![23]));
    assert!(says_at(&mut app, "content-says").contains("once Confluence gives it"));
    says(&mut app, WikiEvent::Changed(vec![23]));
    assert_eq!(
        says_at(&mut app, "content-says"),
        "https://example.com/plan"
    );
    says(&mut app, WikiEvent::Changed(vec![23]));
    assert_eq!(count.load(Ordering::Relaxed), 2);
}

#[gpui_kit::test]
fn nothing_is_in_front(cx: &mut TestAppContext) {
    let mut app = open(cx);
    resize(&mut app, 720., 640.);
    let work = format!("{SITE}/browse/AB-3");
    go(&mut app, 3);
    follow(&mut app, &work, How::Here);
    assert!(!is_on_screen(&mut app, "page"));
    go(&mut app, 3);
    assert!(is_on_screen(&mut app, "page"));
    assert_eq!(panel_item(&mut app), None);
    // Also when it was left like that for Jira.
    follow(&mut app, &work, How::Here);
    app.click("side-jira");
    go(&mut app, 3);
    assert!(is_on_screen(&mut app, "page"));

    // A list, from the sidebar.
    let recent = |app: &mut TestApp| {
        with(app, |shell, window, cx| {
            shell.go(Screen::Wiki(WikiScreen::Recent), window, cx);
        });
    };
    recent(&mut app);
    follow(&mut app, &page_url(2), How::Side);
    follow(&mut app, &page_url(4), How::Behind);
    recent(&mut app);
    assert_eq!(side(&mut app), None);
    // What waits has a sign there too, and not in Jira.
    assert!(is_on_screen(&mut app, "next-in-side"));
    app.click("side-jira");
    with(&mut app, |shell, window, cx| shell.open_item(2, window, cx));
    assert!(!is_on_screen(&mut app, "next-in-side"));
    recent(&mut app);
    app.click("next-in-side");
    assert_eq!(side(&mut app), Some(4));
}

#[gpui_kit::test]
fn side_page_catches_up(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    follow(&mut app, &page_url(2), How::Side);
    app.click("side-jira");
    publish(&mut app, long(5), 2);
    app.click("side-confluence");
    settle(&mut app);
    let count = with(&mut app, |shell, _, cx| {
        let page = shell.side_page().unwrap();
        page.read(cx).reader.read(cx).blocks().len()
    });
    assert_eq!(count, 5);

    // The palette is about it while the keyboard is on one of its buttons.
    focus_page(&mut app);
    with(&mut app, |shell, window, cx| {
        let page = shell.side_page().unwrap();
        page.read(cx).focus(cx).focus(window, cx);
    });
    press(&mut app, "shift-tab");
    assert!(in_side(&mut app));
    choose_command(&mut app, "Copy link to this page");
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(copied.contains("/2/"), "{copied}");
}

#[gpui_kit::test]
fn link_to_a_folder(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let folder = Content {
            kind: Kind::Folder,
            ..content(30, "Folder")
        };
        let inside = Content {
            parent: Some(30),
            ..content(31, "Inside")
        };
        store.put_content(&[folder, inside]).unwrap();
    });
    go(&mut app, 31);
    app.window(|window, cx| window.right_click(("crumb", 30_u64), cx));
    settle(&mut app);
    crate::board::tests::click_in_menu(&mut app, "Copy link");
    settle(&mut app);
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert_eq!(copied, format!("{SITE}/wiki/spaces/HR/folder/30"));
}

#[gpui_kit::test]
fn news_of_work_items(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let card = json!({"type": "paragraph", "content": [{"type": "inlineCard",
            "attrs": {"url": format!("{SITE}/browse/AB-3")}}]});
        store.put_text(4, &text("Below it", vec![card], 2)).unwrap();
    });
    go(&mut app, 4);
    let shows = |app: &mut TestApp, words: &str| {
        let lines = on_page(app, |page, cx| page.reader.read(cx).lines_in_view());
        lines.iter().any(|it| it.0.contains(words))
    };
    assert!(shows(&mut app, "Work item 3"));
    store(&mut app, |store| {
        let changed = item(3, TO_DO, json!({"summary": "Another name"}));
        store.save_work_items(&[changed]).unwrap();
    });
    app.sync_says(SyncEvent::WorkItemsChanged {
        keys: vec!["AB-3".into()],
    });
    settle(&mut app);
    assert!(shows(&mut app, "Another name"));
}

#[gpui_kit::test]
fn focus_and_goals_without_a_text(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store.put_content(&[content(25, "Without text")]).unwrap();
    });
    go(&mut app, 25);
    says(&mut app, WikiEvent::CantOpen(25, Asked::Offline));
    app.click("try-again");
    let on_text = with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).focus(cx).is_focused(window)
    });
    assert!(on_text);

    // Nobody knows whether the comment is there.
    go(&mut app, 2);
    says(&mut app, WikiEvent::CantOpen(2, Asked::Offline));
    let url = format!("{SITE}/wiki/spaces/HR/pages/2/Long?focusedCommentId=102");
    follow(&mut app, &url, How::Here);
    app.wait(std::time::Duration::from_secs(11));
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert_eq!(said, "Jirst can't get that comment now");
}

#[gpui_kit::test]
fn rows_keep_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let inside = |id| Content {
        parent: Some(30),
        ..content(id, "Inside")
    };
    wiki(&mut app, |store| {
        let folder = Content {
            kind: Kind::Folder,
            ..content(30, "Folder")
        };
        store
            .put_content(&[folder, inside(41), inside(42), inside(43)])
            .unwrap();
    });
    go(&mut app, 30);
    let on = |app: &mut TestApp| {
        with(app, |shell, window, cx| {
            let page = shell.open_page().unwrap();
            let rows = &page.read(cx).rows;
            rows.iter()
                .find(|it| it.1.is_focused(window))
                .map(|it| it.0)
        })
    };
    tab_into_page(&mut app);
    press(&mut app, "end");
    assert_eq!(on(&mut app), Some(43));
    wiki(&mut app, |store| {
        store.put_content(&[inside(40)]).unwrap();
    });
    says(&mut app, WikiEvent::Tree(7));
    assert_eq!(on(&mut app), Some(43));
    wiki(&mut app, |store| store.remove(&[43]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![43]));
    settle(&mut app);
    assert_eq!(on(&mut app), Some(42));
}

#[gpui_kit::test]
fn parents_in_a_loop(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        // The overview is in itself, and two others are in each other.
        let home = content(1, "People overview");
        let one = Content {
            parent: Some(51),
            ..content(50, "One")
        };
        let other = Content {
            parent: Some(50),
            ..content(51, "Other")
        };
        store.put_content(&[home, one, other]).unwrap();
    });
    for id in [1, 4, 50] {
        go(&mut app, id);
        assert_eq!(main(&mut app), Some(id));
    }
    assert!(is_on_screen(&mut app, ("crumb", 51_u64)));
}
