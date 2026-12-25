use jirst_core::timeline::LinksAs;

use super::*;
use crate::timeline::Wanted;

pub(crate) const BLOCKS: &str = "20";
pub(crate) const RELATES: &str = "21";

fn kind(id: &str) -> Value {
    match id {
        BLOCKS => json!({"id": id, "name": "Blocks", "inward": "is blocked by",
            "outward": "blocks"}),
        _ => json!({"id": id, "name": "Relates", "inward": "relates to",
            "outward": "relates to"}),
    }
}

/// Adds a link to both of its ends, or to the one that is here.
pub(crate) fn link(items: &mut [WorkItem], id: u64, of: &str, from: u64, to: u64) {
    for (item, side, other) in [(from, "outwardIssue", to), (to, "inwardIssue", from)] {
        let Some(item) = items.iter_mut().find(|it| it.id == item) else {
            continue;
        };
        let end = json!({"id": other.to_string(), "key": format!("AB-{other}"),
            "fields": {"summary": "Somewhere else"}});
        let link = json!({"id": id.to_string(), "type": kind(of), side: end});
        match item.fields["issuelinks"].as_array_mut() {
            Some(links) => links.push(link),
            None => item.fields["issuelinks"] = json!([link]),
        }
    }
}

/// The plan with story 7 after story 2, and epic 8 with story 9.
pub(crate) fn more() -> Vec<WorkItem> {
    let mut items = plan();
    items.push(item(
        7,
        TO_DO,
        dates(12, 18, below(1, json!({"summary": "Check"}))),
    ));
    items.push(epic(8, "House"));
    items.push(item(
        9,
        TO_DO,
        dates(14, 16, below(8, json!({"summary": "Paint"}))),
    ));
    items
}

pub(crate) fn know_links(store: &mut Store) {
    let all = [BLOCKS, RELATES].map(|id| Reference {
        kind: RefKind::LinkType,
        id: id.into(),
        name: kind(id)["name"].as_str().unwrap().into(),
        json: kind(id),
    });
    store.replace_references(RefKind::LinkType, &all).unwrap();
}

fn with_links(cx: &mut TestAppContext, items: Vec<WorkItem>) -> TestApp<'_> {
    begin_with(cx, settings("10"), items, know_links)
}

/// Every line in view, whether it is late, and whether it has an arrow.
fn lines(app: &mut TestApp) -> Vec<(String, bool, bool)> {
    let chart = chart(app);
    app.cx.read(|cx| chart.read(cx).lines_now(cx))
}

fn line(words: &str, late: bool, arrow: bool) -> (String, bool, bool) {
    (words.into(), late, arrow)
}

fn label(app: &mut TestApp, id: impl Into<gpui_kit::ElementId>) -> String {
    let id = id.into();
    let label = app.window(|window, _| window.find(id).label().map(String::from));
    label.unwrap_or_default()
}

fn click_at(app: &mut TestApp, at: Point<Pixels>) {
    down(app, at);
    up(app, at);
}

fn drag_link(app: &mut TestApp, from: (&'static str, usize), to: Point<Pixels>) {
    let from = bounds(app, from).center();
    down(app, from);
    self::to(app, from + point(px(12.), px(6.)));
    self::to(app, to);
}

fn made(app: &mut TestApp) -> Vec<(u64, u64)> {
    let made = edits(app).into_iter().filter_map(|edit| match edit.change {
        Change::Link { other, .. } => Some((edit.item, other.id)),
        _ => None,
    });
    made.collect()
}

#[gpui_kit::test]
fn between_bars(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 3);
    link(&mut items, 71, BLOCKS, 2, 7);
    items.extend((100..200).map(|id| item(id, TO_DO, dates(0, 3, below(1, json!({}))))));
    let mut app = with_links(cx, items);
    let late = line("AB-2 blocks AB-3, these dates overlap", true, true);
    assert_eq!(
        lines(&mut app),
        [late.clone(), line("AB-2 blocks AB-7", false, true)]
    );
    // It leaves at the end of the one, and turns before the other rows.
    let bar = bounds(&mut app, ("bar", 1usize));
    let down = bounds(&mut app, ("link", 0usize));
    assert!(down.left() > bar.right() && down.left() < bar.right() + px(24.));
    assert!(down.top() >= bar.center().y - px(1.));
    // A screen reader hears it on the row too.
    assert!(label(&mut app, ("line", 1usize)).ends_with(&format!("{}. AB-2 blocks AB-7", late.0)));

    // Only those in view are drawn.
    app.window(|window, cx| {
        window.scroll("bars", ScrollDelta::Pixels(point(px(0.), px(-1500.))), cx)
    });
    frames(&mut app);
    assert!(lines(&mut app).is_empty());
}

#[gpui_kit::test]
fn late_while_it_moves(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 71, BLOCKS, 2, 7);
    let mut app = with_links(cx, items);
    assert!(!lines(&mut app)[0].1);
    let from = bounds(&mut app, ("bar", 1usize)).center();
    down(&mut app, from);
    to(&mut app, from + point(px(120.), px(0.)));
    assert!(lines(&mut app)[0].1);
    press(&mut app, "escape");
    assert!(!lines(&mut app)[0].1);
}

#[gpui_kit::test]
fn closed_parent(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 9);
    link(&mut items, 71, BLOCKS, 3, 9);
    link(&mut items, 72, BLOCKS, 2, 3);
    let mut app = with_links(cx, items);
    assert_eq!(lines(&mut app).len(), 3);
    change(&mut app, |list, _| {
        list.view.rows.closed = vec!["1/".into()]
    });
    // One line for both. The link below that parent has no line.
    let both = "AB-2 blocks AB-9. AB-3 blocks AB-9";
    assert_eq!(lines(&mut app), [line(both, false, true)]);
    let at = bounds(&mut app, ("link", 0usize)).center();
    click_at(&mut app, at);
    // The list names the children.
    assert!(label(&mut app, ("link-side", 0usize)).starts_with("AB-2 Fix the roof, "));
    assert!(label(&mut app, ("link-side", 2usize)).starts_with("AB-3 Order panels, "));
}

#[gpui_kit::test]
fn one_end_has_no_bar(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 6);
    link(&mut items, 71, BLOCKS, 99, 2);
    let mut app = with_links(cx, items);
    assert!(lines(&mut app).is_empty());
    let words = label(&mut app, ("links", 1usize));
    assert_eq!(words, "AB-2 blocks AB-6. AB-99 blocks AB-2");
    app.window(|window, cx| window.click(("links", 1usize), cx));
    app.settle();
    frames(&mut app);
    let far = label(&mut app, ("link-side", 2usize));
    let near = label(&mut app, ("link-side", 0usize));
    let ends = [far, near];
    assert!(
        ends.iter()
            .any(|it| it.starts_with("AB-99 Somewhere else, Not in the"))
    );
    assert!(ends.iter().any(|it| it.starts_with("AB-2 Fix the roof, ")));
}

#[gpui_kit::test]
fn make_one(cx: &mut TestAppContext) {
    let mut app = with_links(cx, more());
    // Rows: 1, 2, 3, 7, 6, 8, 9.
    let row = bounds(&mut app, ("line", 3usize));
    let there = point(row.left() + px(40.), row.center().y);
    drag_link(&mut app, ("link-end-dot", 1), there);
    assert_eq!(label(&mut app, "join-words"), "AB-2 blocks AB-7");
    // Escape puts it back.
    press(&mut app, "escape");
    up(&mut app, there);
    assert!(made(&mut app).is_empty());

    drag_link(&mut app, ("link-end-dot", 1), there);
    up(&mut app, there);
    assert_eq!(made(&mut app), [(2, 7)]);
    assert_eq!(lines(&mut app), [line("AB-2 blocks AB-7", false, true)]);

    // There already, also from the other side.
    let two = bounds(&mut app, ("bar", 1usize)).center();
    drag_link(&mut app, ("link-start", 3), two);
    assert_eq!(label(&mut app, "join-words"), "Linked already");
    up(&mut app, two);
    assert_eq!(made(&mut app).len(), 1);
    // On itself.
    drag_link(&mut app, ("link-end-dot", 1), two);
    up(&mut app, two);
    assert_eq!(made(&mut app).len(), 1);

    // The one that ends first blocks, wherever someone starts.
    let nine = bounds(&mut app, ("bar", 6usize)).center();
    drag_link(&mut app, ("link-end-dot", 3), nine);
    up(&mut app, nine);
    assert_eq!(made(&mut app)[1..], [(9, 7)]);

    // From the keyboard, or with only a click on the dot.
    let dot = bounds(&mut app, ("link-end-dot", 1usize)).center();
    click_at(&mut app, dot);
    assert!(is_on_screen(&mut app, "create-linked"));
    app.click("close-link");
    menu_at(&mut app, 1);
    assert!(has_label(&mut app, "Link work item"));
}

#[gpui_kit::test]
fn may_not_link(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 3);
    let mut app = begin_with(cx, settings("10"), items, |store| {
        know_links(store);
        let may = May {
            link: false,
            ..May::everything()
        };
        know(store, "1", story(), &may);
    });
    assert!(!is_there(&mut app, ("link-end-dot", 1usize)));
    let at = bounds(&mut app, ("link", 0usize)).center();
    click_at(&mut app, at);
    assert!(is_there(&mut app, "links"));
    assert!(!is_there(&mut app, ("remove-link", 0usize)));
}

#[gpui_kit::test]
fn look_and_remove(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 3);
    let mut app = with_links(cx, items);
    let at = bounds(&mut app, ("link", 0usize)).center();
    // A dot lies over the line, so that part doesn't light up.
    let dot = bounds(&mut app, ("link-end-dot", 1usize)).center();
    let chart = chart(&mut app);
    app.cx.read(|cx| {
        assert!(!chart.read(cx).is_on_link(dot, cx));
        assert!(chart.read(cx).is_on_link(at, cx));
    });
    click_at(&mut app, at);
    assert!(is_there(&mut app, ("overlap", 0usize)));
    press(&mut app, "escape");
    frames(&mut app);
    assert!(!is_there(&mut app, "links"));
    // The menu of the bar has the same.
    menu_at(&mut app, 1);
    click_label(&mut app, "Show dependencies");
    frames(&mut app);
    assert!(is_there(&mut app, "links"));
    // News doesn't take it away while someone reads.
    crate::board::tests::news(&mut app, crate::board::tests::changed(&[7]));
    frames(&mut app);
    app.window(|window, cx| window.click(("remove-link", 0usize), cx));
    app.settle();
    frames(&mut app);
    assert!(has_label(
        &mut app,
        "Remove the link between AB-2 and AB-3?"
    ));
    assert!(edits(&mut app).is_empty());
    app.click("ok");
    frames(&mut app);
    let all = edits(&mut app);
    assert!(matches!(&all[..], [edit] if matches!(edit.change, Change::Unlink { .. })));
    assert!(lines(&mut app).is_empty());
}

/// A line runs over an empty row, where a click gives dates.
#[gpui_kit::test]
fn line_over_an_empty_row(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 9);
    let mut app = with_links(cx, items);
    let x = bounds(&mut app, ("link", 0usize)).center().x;
    let y = bounds(&mut app, ("line", 4usize)).center().y;
    click_at(&mut app, point(x, y));
    assert!(is_there(&mut app, "links"));
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn other_link_types(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, RELATES, 2, 3);
    let mut app = with_links(cx, items);
    assert!(lines(&mut app).is_empty());
    choose(&mut app, &["Dependencies", "Relates"]);
    assert_eq!(
        lines(&mut app),
        [line("AB-2 relates to AB-3", false, false)]
    );
}

#[gpui_kit::test]
fn lines_badges_off(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 3);
    let mut app = with_links(cx, items);
    assert!(!is_there(&mut app, ("links", 1usize)));
    choose(&mut app, &["Dependencies", "Badges"]);
    assert!(lines(&mut app).is_empty());
    let wide = |app: &mut TestApp| bounds(app, ("links", 1usize)).size.width;
    assert!(is_there(&mut app, ("links", 2usize)));
    // A picture has them too, or it would seem that nothing waits.
    assert!(svg(&mut app, -20, 40).contains(">Its links<"));
    let with_number = wide(&mut app);
    choose(&mut app, &["Dependencies", "Number on badges"]);
    assert!(wide(&mut app) < with_number);
    choose(&mut app, &["Dependencies", "Off"]);
    assert!(!is_there(&mut app, ("links", 1usize)));
    assert!(!is_there(&mut app, ("link-end-dot", 1usize)));
    let list = view(&mut app);
    let links = app.cx.read(|cx| list.read(cx).view.time.clone().unwrap());
    assert!(links.links == LinksAs::Off && !links.counts);
}

/// Then Jira has no types of links.
#[gpui_kit::test]
fn linking_is_off(cx: &mut TestAppContext) {
    let mut app = begin(cx, more());
    app.click("timeline-settings");
    assert!(has_label(&mut app, "Colour of the bars"));
    assert!(!has_label(&mut app, "Dependencies"));
    assert!(!is_there(&mut app, ("link-end-dot", 1usize)));
}

fn svg(app: &mut TestApp, from: i64, to: i64) -> String {
    let chart = chart(app);
    let wanted = Wanted {
        name: "Alpha board".into(),
        from: day(from),
        to: day(to),
        zoom: Zoom::Months,
    };
    app.window(|window, cx| chart.update(cx, |chart, cx| chart.svg(&wanted, window, cx)))
}

#[gpui_kit::test]
fn picture(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 3);
    items[2].fields["summary"] = json!("Dach & <b>屋根</b> ]]> 🏠 \u{1}\u{ffff}");
    items[6].fields["summary"] = json!("A long name ".repeat(40));
    let mut app = with_links(cx, items);
    let svg = svg(&mut app, -20, 40);
    for text in [
        ">Alpha board, ",
        ">AB-2<",
        ">Fix the roof<",
        "Dach &amp; &lt;b&gt;屋根&lt;/b&gt; ]]&gt; 🏠 <",
        "stroke-dasharray",
        "The colour of its epic",
        "The second starts too early",
        ">Today, ",
    ] {
        assert!(svg.contains(text), "{text}: {svg}");
    }
    let long = svg.split(">A long name").nth(1).unwrap();
    assert!(long.split_once("</text>").unwrap().0.ends_with('…'));
    // Nothing in it is loaded from somewhere.
    assert!(!svg.contains("href") && !svg.contains("<image") && !svg.contains("@import"));
    assert_eq!(svg.matches("url(").count(), svg.matches("url(#").count());
    let name = r#"xmlns="http://www.w3.org/2000/svg""#;
    assert!(!svg.replace(name, "").contains("://"));
    crate::timeline::png(&svg).unwrap();
}

#[gpui_kit::test]
fn more_rows_than_fit(cx: &mut TestAppContext) {
    let mut items = more();
    items.extend((100..700).map(|id| item(id, TO_DO, dates(0, 3, below(1, json!({}))))));
    let mut app = with_links(cx, items);
    app.click("export");
    frames(&mut app);
    let note = label(&mut app, "export-note");
    assert_eq!(
        note,
        "This timeline has 607 rows. The picture has the first 500."
    );
    let svg = svg(&mut app, 0, 30);
    assert!(svg.contains("The first 500 of 607 rows"));
    assert!(svg.contains(">AB-100<") && !svg.contains(">AB-699<"));
}

#[gpui_kit::test]
fn export(cx: &mut TestAppContext) {
    let mut app = with_links(cx, more());
    let folder = app.dir.path().join("Downloads");
    std::fs::create_dir_all(&folder).unwrap();
    let there = folder.clone();
    let chart = chart(&mut app);
    app.window(|_, cx| chart.update(cx, |chart, _| chart.downloads = Some(there)));
    app.click("export");
    frames(&mut app);
    assert!(!is_there(&mut app, "export-note"));

    let style = crate::fields::DateStyle::of_system();
    let type_days = |app: &mut TestApp, from: i64, to: i64| {
        press(app, "secondary-a");
        type_text(app, &style.write(day(from)));
        press(app, "tab");
        press(app, "secondary-a");
        type_text(app, &style.write(day(to)));
    };
    // It says what is wrong, and stays open.
    type_days(&mut app, 5, 0);
    press(&mut app, "enter");
    let wrong = |app: &mut TestApp| label(app, "wrong-days");
    assert_eq!(wrong(&mut app), "The last day is before the first");
    press(&mut app, "shift-tab");
    type_days(&mut app, 0, 50_000);
    app.click("export-Weeks");
    app.click("save-picture");
    assert!(wrong(&mut app).starts_with("This picture would be too large"));
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);

    app.click("export-Months");
    app.window(|window, cx| {
        let last = window.find_by_label("Last day").bounds().center();
        window.pointer_down(last, MouseButton::Left, cx);
        window.pointer_up(last, MouseButton::Left, cx);
    });
    press(&mut app, "secondary-a");
    type_text(&mut app, &style.write(day(30)));
    app.click("save-picture");
    frames(&mut app);
    let saved = std::fs::read_dir(&folder).unwrap().next();
    let saved = saved.unwrap().unwrap();
    let name = saved.file_name().into_string().unwrap();
    assert_eq!(name, format!("Alpha board {} to {}.png", day(0), day(30)));
    assert!(std::fs::read(saved.path()).unwrap().starts_with(b"\x89PNG"));
    assert!(!is_there(&mut app, "save-picture"));
}

/// Something that the board leaves out keeps its dates, also when a link says that it is there.
#[gpui_kit::test]
fn moves_nothing_that_is_elsewhere(cx: &mut TestAppContext) {
    let mut items = more();
    items.push(item(50, TO_DO, dates(1, 2, below(1, json!({})))));
    link(&mut items, 70, BLOCKS, 50, 2);
    let board = BoardSettings {
        filter: Some("issuekey != AB-50 ORDER BY Rank".into()),
        ..settings("10")
    };
    let mut app = begin_with(cx, board, items, know_links);
    assert_eq!(rows(&mut app).len(), 7);
    let words = "AB-50 blocks AB-2, these dates overlap";
    assert_eq!(label(&mut app, ("links", 1usize)), words);
    pull(&mut app, ("bar", 0usize), 24.);
    let moved = moves(&mut app);
    assert!(!moved.is_empty() && !moved.iter().any(|it| it.starts_with("50 ")));
    // The link goes away from the end that is here.
    app.window(|window, cx| window.click(("links", 1usize), cx));
    frames(&mut app);
    app.window(|window, cx| window.click(("remove-link", 0usize), cx));
    app.settle();
    frames(&mut app);
    assert!(has_label(
        &mut app,
        "Remove the link between AB-2 and AB-50?"
    ));
}

#[gpui_kit::test]
fn hidden_by_the_filter(cx: &mut TestAppContext) {
    let mut items = more();
    link(&mut items, 70, BLOCKS, 2, 9);
    let mut app = with_links(cx, items);
    change(&mut app, |list, _| {
        list.view.rows.closed = vec!["1/".into()];
        list.view.jql = Some("issuekey != AB-2".into());
    });
    assert_eq!(rows(&mut app), ["1+", "6", "8", "  9"]);
    assert!(lines(&mut app).is_empty());
}
