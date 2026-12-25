//! Dragging cards over the board, up to the edits that come from it.

use std::{cell::RefCell, rc::Rc, time::Duration};

use gpui_kit::{
    MouseButton, ScrollDelta,
    test::{TestEventExt, TestWindowExt},
};
use jirst_core::{
    board::{Answer, BoardSettings, Swimlanes},
    edits::Place,
};

use super::*;
use crate::board::{
    BoardEvent, End,
    tests::{change_view, subtask},
};

const RANK: &str = "customfield_1";

pub(super) fn know(app: &mut TestApp, id: u64, all: &[Transition]) {
    let all = all.to_vec();
    store(app, |store| {
        let now = store.work_item_in_jira(id).unwrap().unwrap();
        let now = now.fields["status"]["id"].as_str().unwrap().to_string();
        store.save_transitions(id, &now, &all).unwrap();
    });
}

/// From every status to every other one, without forms.
pub(super) fn everywhere() -> Vec<Transition> {
    vec![
        transition("1", "To do", TO_DO, false),
        transition("2", "Doing", DOING, false),
        transition("3", "Done", DONE, false),
    ]
}

/// These cards, which can go everywhere.
fn open_with(
    cx: &mut TestAppContext,
    settings: BoardSettings,
    items: Vec<WorkItem>,
) -> TestApp<'_> {
    let ids: Vec<u64> = items.iter().map(|item| item.id).collect();
    let mut app = start(cx, settings, items);
    for id in ids {
        know(&mut app, id, &everywhere());
    }
    app
}

/// Work items 1 to 3 to do, and 4 to 6 in progress.
fn six(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=6).map(|id| {
        let at = if id < 4 { TO_DO } else { DOING };
        item(id, at, json!({"status": status(at).json}))
    });
    open_with(cx, settings("10"), items.collect())
}

fn bounds(app: &mut TestApp, id: &'static str) -> Bounds<Pixels> {
    app.window(|window, _| window.find(id).bounds())
}

/// The middle of a column, below its cards.
pub(super) fn column(app: &mut TestApp, at: usize) -> Point<Pixels> {
    app.window(|window, _| {
        let mut columns = window.elements().into_iter().filter(|it| {
            let id = it.path().last().map(ToString::to_string);
            id.is_some_and(|id| id == format!("column-{at}"))
        });
        let column = columns.next_back().expect("no such column").bounds();
        point(column.center().x, column.bottom() - px(120.))
    })
}

/// Takes a card or sub-task by its middle.
pub(super) fn pick(app: &mut TestApp, id: &'static str) {
    let at = bounds(app, id).center();
    app.window(|window, cx| {
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_move(at + point(px(4.), px(0.)), Some(MouseButton::Left), cx);
    });
    app.settle();
}

pub(super) fn hold_at(app: &mut TestApp, at: Point<Pixels>) {
    app.window(|window, cx| window.pointer_move(at, Some(MouseButton::Left), cx));
    app.settle();
}

pub(super) fn release(app: &mut TestApp, at: Point<Pixels>) {
    hold_at(app, at);
    app.window(|window, cx| window.pointer_up(at, MouseButton::Left, cx));
    app.settle();
}

/// Just above or below the middle of a card.
pub(super) fn near(app: &mut TestApp, id: &'static str, below: f32) -> Point<Pixels> {
    bounds(app, id).center() + point(px(0.), px(below))
}

fn is_held(app: &mut TestApp) -> bool {
    app.window(|_, cx| cx.has_active_drag())
}

/// What the board says from now on.
pub(super) fn said(app: &mut TestApp) -> Rc<RefCell<Vec<String>>> {
    let said = Rc::new(RefCell::new(Vec::new()));
    let (all, area) = (said.clone(), area(app));
    app.cx.update(|cx| {
        let hear = move |_, event: &BoardEvent, _: &mut App| match event {
            BoardEvent::Say(text) | BoardEvent::LetGo(text) => all.borrow_mut().push(text.clone()),
            _ => {}
        };
        cx.subscribe(&area, hear).detach();
    });
    said
}

/// What there is to read in the parts of a column.
fn parts(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = window.elements().into_iter().filter(|it| {
            let id = it.path().last().map(ToString::to_string);
            id.is_some_and(|id| id.starts_with("part-") || id == "hint")
        });
        all.filter_map(|it| it.label().map(String::from)).collect()
    })
}

fn moved_to(edit: &Edit) -> Option<&str> {
    match &edit.change {
        Change::Status { to, .. } => Some(&to.id),
        _ => None,
    }
}

fn placed(edit: &Edit) -> Option<Place> {
    match &edit.change {
        Change::Rank { place, .. } => Some(*place),
        _ => None,
    }
}

#[gpui_kit::test]
fn drag_to_another_column(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let to = column(&mut app, DONE);
    pick(&mut app, "card-AB-2");
    hold_at(&mut app, to);
    assert!(is_held(&mut app));
    assert!(edits(&mut app).is_empty());
    release(&mut app, to);
    assert_eq!(cards(&mut app), [vec![1, 3], vec![4, 5, 6], vec![2]]);
    let edits = edits(&mut app);
    // The column was empty, so there is nothing to give it a place next to.
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(moved_to(&edits[0]), Some("2"));
    // A drag isn't a click.
    let area = area(&mut app);
    assert_eq!(app.cx.read(|cx| area.read(cx).current()), None);
}

#[gpui_kit::test]
fn drop_with_a_rank(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let to = near(&mut app, "card-AB-5", -10.);
    pick(&mut app, "card-AB-1");
    hold_at(&mut app, to);
    assert!(is_on_screen(&mut app, "drop-line"));
    release(&mut app, to);
    assert_eq!(cards(&mut app), [vec![2, 3], vec![4, 1, 5, 6], vec![]]);
    let first = edits(&mut app);
    assert_eq!(first.len(), 2, "{first:?}");
    assert_eq!(moved_to(&first[0]), Some("1"));
    assert_eq!(placed(&first[1]), Some(Place::Before(5)));

    // In its own column only the place changes. Below the last one is after it.
    app.wait(Duration::from_secs(1));
    let to = column(&mut app, TO_DO);
    pick(&mut app, "card-AB-2");
    release(&mut app, to);
    assert_eq!(cards(&mut app)[TO_DO], [3, 2]);
    let all = edits(&mut app);
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(placed(&all[2]), Some(Place::After(3)));
}

#[gpui_kit::test]
fn the_same_place_changes_nothing(cx: &mut TestAppContext) {
    let mut app = six(cx);
    for (id, below) in [("card-AB-1", 10.), ("card-AB-2", 12.), ("card-AB-3", -10.)] {
        let to = near(&mut app, id, below);
        pick(&mut app, "card-AB-2");
        hold_at(&mut app, to);
        assert!(!is_on_screen(&mut app, "drop-line"), "{id}");
        release(&mut app, to);
        app.wait(Duration::from_secs(1));
    }
    // Next to the columns.
    pick(&mut app, "card-AB-2");
    release(&mut app, point(px(20.), px(400.)));
    assert!(edits(&mut app).is_empty());
    assert!(!is_held(&mut app));
}

/// To do, and a column with the other two statuses.
fn two_in_one() -> BoardSettings {
    let mut settings = settings("10");
    let done = settings.columns.remove(DONE);
    settings.columns[DOING].statuses.extend(done.statuses);
    settings
}

#[gpui_kit::test]
fn column_with_two_statuses(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({"status": status(TO_DO).json})),
        item(2, DOING, json!({"status": status(DOING).json})),
    ];
    let mut app = open_with(cx, two_in_one(), items);
    know(&mut app, 1, &everywhere()[2..]);
    let low = column(&mut app, DOING);
    let high = near(&mut app, "card-AB-2", 0.);
    pick(&mut app, "card-AB-1");
    hold_at(&mut app, high);
    let labels = ["Doing: Not allowed from here", "Done"];
    assert_eq!(parts(&mut app), labels);
    release(&mut app, high);
    assert!(edits(&mut app).is_empty());
    assert_eq!(cards(&mut app), [[1], [2]]);

    app.wait(Duration::from_secs(1));
    pick(&mut app, "card-AB-1");
    release(&mut app, low);
    // Its rank says where it goes.
    let edits = edits(&mut app);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(moved_to(&edits[0]), Some("2"));
    assert_eq!(cards(&mut app), [vec![], vec![1, 2]]);
}

#[gpui_kit::test]
fn not_allowed(cx: &mut TestAppContext) {
    let mut app = six(cx);
    know(&mut app, 1, &everywhere()[..2]);
    let to = column(&mut app, DONE);
    pick(&mut app, "card-AB-1");
    hold_at(&mut app, to);
    assert_eq!(parts(&mut app), ["Not allowed from here"]);
    let cursor = app.window(|_, cx| cx.active_drag_cursor_style());
    assert_eq!(cursor, Some(gpui_kit::CursorStyle::OperationNotAllowed));
    release(&mut app, to);
    assert!(edits(&mut app).is_empty());
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);
}

#[gpui_kit::test]
fn no_ranking_here(cx: &mut TestAppContext) {
    let mut by_status = settings("10");
    by_status.filter = Some("ORDER BY status".into());
    let items = (1..=3).map(|id| item(id, TO_DO, json!({"status": status(TO_DO).json})));
    let mut app = open_with(cx, by_status, items.collect());
    let to = near(&mut app, "card-AB-3", 10.);
    pick(&mut app, "card-AB-1");
    hold_at(&mut app, to);
    assert_eq!(parts(&mut app), ["Ordered by the board's filter"]);
    assert!(!is_on_screen(&mut app, "drop-line"));
    release(&mut app, to);
    assert!(edits(&mut app).is_empty());
    // The menu doesn't offer it.
    app.wait(Duration::from_secs(1));
    app.window(|window, cx| window.right_click("card-AB-1", cx));
    app.settle();
    assert!(has_label(&mut app, "Change status"));
    assert!(!has_label(&mut app, "Move to top"));
}

/// Jira gives these moves, once `Fake::transitions` is asked.
fn answers(app: &mut TestApp, moves: Option<Vec<Transition>>) {
    let moves = Mutex::new(moves);
    let fake = Fake {
        moves,
        ..Fake::default()
    };
    jira(app, fake);
}

/// One card whose moves aren't here, and Jira's answer to come.
fn unknown(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = vec![item(1, TO_DO, json!({"status": status(TO_DO).json}))];
    start(cx, settings("10"), items)
}

#[gpui_kit::test]
fn unknown_transitions(cx: &mut TestAppContext) {
    let mut app = unknown(cx);
    answers(&mut app, Some(everywhere()[..2].to_vec()));
    let (doing, done) = (column(&mut app, DOING), column(&mut app, DONE));
    let at = bounds(&mut app, "card-AB-1").center();
    // Everything up to the drop, before the answer.
    app.window(|window, cx| {
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_move(at + point(px(4.), px(0.)), Some(MouseButton::Left), cx);
        window.pointer_move(done, Some(MouseButton::Left), cx);
        window.render_frame(cx);
    });
    app.window(|window, _| {
        assert!(window.try_find_by_label("Asking Jira…").is_some());
    });
    app.settle();
    assert_eq!(parts(&mut app), ["Not allowed from here"]);
    hold_at(&mut app, doing);
    assert!(parts(&mut app).is_empty());
    app.window(|window, cx| window.pointer_up(doing, MouseButton::Left, cx));
    app.settle();
    assert_eq!(moved_to(&edits(&mut app)[0]), Some("1"));
}

/// Drops card 1 before Jira could answer.
pub(super) fn drop_at_once(app: &mut TestApp, to: Point<Pixels>) {
    let at = bounds(app, "card-AB-1").center();
    app.window(|window, cx| window.drag(at, to, cx));
}

#[gpui_kit::test]
fn dropped_before_the_answer(cx: &mut TestAppContext) {
    let mut app = unknown(cx);
    let said = said(&mut app);
    answers(&mut app, Some(everywhere()[..2].to_vec()));
    let (doing, done) = (column(&mut app, DOING), column(&mut app, DONE));
    drop_at_once(&mut app, done);
    // It waits there.
    assert_eq!(cards(&mut app), [vec![], vec![], vec![1]]);
    assert!(edits(&mut app).is_empty());
    app.settle();
    assert_eq!(cards(&mut app), [vec![1], vec![], vec![]]);
    assert_eq!(said.take(), ["AB-1 can't go to Done from here"]);
    app.wait(Duration::from_secs(1));
    drop_at_once(&mut app, doing);
    app.settle();
    assert_eq!(cards(&mut app), [vec![], vec![1], vec![]]);
    assert_eq!(edits(&mut app).len(), 1);
}

#[gpui_kit::test]
fn newer_choice_before_the_answer(cx: &mut TestAppContext) {
    let mut app = unknown(cx);
    answers(&mut app, Some(everywhere()));
    let done = column(&mut app, DONE);
    drop_at_once(&mut app, done);
    let to = transition("2", "Doing", DOING, false);
    with(&mut app, |shell, window, cx| {
        shell.move_to(1, to, None, window, cx)
    });
    app.settle();
    let all = edits(&mut app);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(moved_to(&all[0]), Some("1"));
    assert_eq!(cards(&mut app), [vec![], vec![1], vec![]]);
}

/// Cards 1 to 3 to do and 4 to 6 in progress, and only the moves of card 1 aren't here.
fn one_unknown(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=6).map(|id| {
        let at = if id < 4 { TO_DO } else { DOING };
        item(id, at, json!({"status": status(at).json}))
    });
    let mut app = start(cx, settings("10"), items.collect());
    for id in 2..=6 {
        know(&mut app, id, &everywhere());
    }
    answers(&mut app, Some(everywhere()));
    app
}

/// A rank says nothing about the status that the card still waits for.
#[gpui_kit::test]
fn rank_before_the_answer(cx: &mut TestAppContext) {
    let mut app = one_unknown(cx);
    let to = near(&mut app, "card-AB-6", -10.);
    drop_at_once(&mut app, to);
    let area = area(&mut app);
    app.window(|_, cx| area.update(cx, |area, cx| area.rank(1, End::Top, cx)));
    app.settle();
    assert_eq!(cards(&mut app), [vec![2, 3], vec![1, 4, 5, 6], vec![]]);
    let all = edits(&mut app);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(placed(&all[0]), Some(Place::Before(4)));
    assert_eq!(moved_to(&all[1]), Some("1"));
}

#[gpui_kit::test]
fn dropped_again_where_it_waits(cx: &mut TestAppContext) {
    let mut app = one_unknown(cx);
    let to = near(&mut app, "card-AB-5", -10.);
    let at = bounds(&mut app, "card-AB-1").center();
    app.window(|window, cx| {
        window.drag(at, to, cx);
        window.render_frame(cx);
        let at = window.find("card-AB-1").bounds().center();
        window.drag(at, at + point(px(4.), px(0.)), cx);
    });
    app.settle();
    assert_eq!(cards(&mut app), [vec![2, 3], vec![4, 1, 5, 6], vec![]]);
    assert_eq!(edits(&mut app).len(), 2);
}

#[gpui_kit::test]
fn dropped_offline(cx: &mut TestAppContext) {
    let mut app = unknown(cx);
    let said = said(&mut app);
    let to = column(&mut app, DONE);
    drop_at_once(&mut app, to);
    app.settle();
    let text = "Jirst doesn't know where this can go yet, and there's no connection";
    assert_eq!(said.take(), [text]);
    assert_eq!(cards(&mut app)[TO_DO], [1]);
    // The same when the answer was there before the drop.
    app.wait(Duration::from_secs(1));
    pick(&mut app, "card-AB-1");
    release(&mut app, to);
    assert_eq!(said.take(), [text]);
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn form_while_dropping(cx: &mut TestAppContext) {
    let mut app = six(cx);
    know(&mut app, 2, &[transition("3", "Finish", DONE, true)]);
    let form = Mutex::new(Some(Vec::new()));
    let fake = Fake {
        form,
        ..Fake::default()
    };
    jira(&mut app, fake);
    let to = column(&mut app, DONE);
    pick(&mut app, "card-AB-2");
    release(&mut app, to);
    assert_eq!(cards(&mut app), [vec![1, 3], vec![4, 5, 6], vec![2]]);
    assert!(edits(&mut app).is_empty());
    // News doesn't put it back.
    news(&mut app, changed(&[4]));
    assert_eq!(cards(&mut app)[DONE], [2]);
    app.click("cancel");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);

    app.wait(Duration::from_secs(1));
    pick(&mut app, "card-AB-2");
    release(&mut app, to);
    press(&mut app, "escape");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);

    app.wait(Duration::from_secs(1));
    pick(&mut app, "card-AB-2");
    release(&mut app, to);
    app.click("send-form");
    assert_eq!(cards(&mut app)[DONE], [2]);
    assert_eq!(edits(&mut app).len(), 1);
}

/// The dialogs close at once then, without telling the board.
#[gpui_kit::test]
fn discarded_form(cx: &mut TestAppContext) {
    let mut app = six(cx);
    know(&mut app, 2, &[transition("3", "Finish", DONE, true)]);
    let form = vec![field("customfield_9", "Reason", true, FieldKind::Text)];
    let fake = Fake {
        form: Mutex::new(Some(form)),
        ..Fake::default()
    };
    jira(&mut app, fake);
    let to = column(&mut app, DONE);
    pick(&mut app, "card-AB-2");
    release(&mut app, to);
    type_text(&mut app, "Because");
    press(&mut app, "escape");
    assert_eq!(cards(&mut app)[DONE], [2]);
    click_label(&mut app, "Discard");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn other_lane(cx: &mut TestAppContext) {
    let with = |at: usize, who: Value| json!({"status": status(at).json, "assignee": who});
    let items = vec![
        item(1, TO_DO, with(TO_DO, who("ann", "Ann"))),
        item(2, TO_DO, with(TO_DO, who("ann", "Ann"))),
        item(3, DOING, with(DOING, who("bo", "Bo"))),
        item(4, DOING, with(DOING, who("bo", "Bo"))),
    ];
    let mut app = open_with(cx, settings("10"), items);
    let said = said(&mut app);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    let to = near(&mut app, "card-AB-4", -10.);
    pick(&mut app, "card-AB-1");
    release(&mut app, to);
    let edits = edits(&mut app);
    assert_eq!(edits.len(), 2, "{edits:?}");
    assert_eq!(moved_to(&edits[0]), Some("1"));
    assert_eq!(placed(&edits[1]), Some(Place::Before(4)));
    let text = "AB-1 stays in its own swimlane. Its assignee decides that.";
    assert_eq!(said.take(), [text]);
    let area = area(&mut app);
    let lanes: Vec<Vec<usize>> = app.cx.read(|cx| {
        let lanes = &area.read(cx).board().unwrap().lanes;
        let counts = lanes
            .iter()
            .map(|it| it.cells.iter().map(Vec::len).collect());
        counts.collect()
    });
    assert_eq!(lanes, [[1, 1, 0], [0, 2, 0]]);
}

/// The cards of a short column can be far above what is in view.
#[gpui_kit::test]
fn below_a_short_column(cx: &mut TestAppContext) {
    let items = (1..=60).map(|id| {
        let at = if id < 58 { TO_DO } else { DOING };
        item(id, at, json!({"status": status(at).json}))
    });
    let mut app = open_with(cx, settings("10"), items.collect());
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    let at = near(&mut app, "card-AB-5", 0.);
    for _ in 0..30 {
        wheel(&mut app, at, -150.);
    }
    let to = point(
        column(&mut app, DOING).x,
        near(&mut app, "card-AB-57", 0.).y,
    );
    pick(&mut app, "card-AB-57");
    hold_at(&mut app, to);
    assert!(!is_on_screen(&mut app, "drop-line"));
    release(&mut app, to);
    let all = edits(&mut app);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(moved_to(&all[0]), Some("1"));
}

/// A story with three sub-tasks, and another story.
fn family(cx: &mut TestAppContext) -> TestApp<'_> {
    let in_status = |id, at: usize| {
        let mut item = subtask(id, 1, at);
        item.fields["status"] = status(at).json;
        item
    };
    let items = vec![
        item(1, TO_DO, json!({"status": status(TO_DO).json})),
        in_status(2, TO_DO),
        in_status(3, TO_DO),
        in_status(4, DONE),
        item(5, TO_DO, json!({"status": status(TO_DO).json})),
    ];
    let mut app = open_with(cx, settings("10"), items);
    app.click("subtasks");
    app
}

fn subtasks(app: &mut TestApp) -> Vec<u64> {
    let area = area(app);
    app.cx.read(|cx| {
        let lanes = &area.read(cx).board().unwrap().lanes;
        let mut cards = lanes[0].cells.iter().flatten();
        cards.find(|card| card.id == 1).unwrap().subtasks.clone()
    })
}

#[gpui_kit::test]
fn sub_task(cx: &mut TestAppContext) {
    let mut app = family(cx);
    assert_eq!(subtasks(&mut app), [2, 3, 4]);
    // Between its siblings.
    let to = near(&mut app, "subtask-AB-4", 6.);
    pick(&mut app, "subtask-AB-2");
    hold_at(&mut app, to);
    assert!(is_on_screen(&mut app, "drop-line"));
    release(&mut app, to);
    assert_eq!(subtasks(&mut app), [3, 4, 2]);
    let all = edits(&mut app);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(placed(&all[0]), Some(Place::After(4)));

    // Another card says nothing about its place, and it stays in the card of its parent.
    let to = column(&mut app, DOING);
    pick(&mut app, "subtask-AB-3");
    release(&mut app, to);
    let all = edits(&mut app);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(moved_to(&all[1]), Some("1"));
    assert_eq!(subtasks(&mut app), [3, 4, 2]);
    assert_eq!(cards(&mut app), [vec![1, 5], vec![], vec![]]);
}

/// GPUI starts a drag after 2 pixels, so a click can be one.
#[gpui_kit::test]
fn sub_task_in_its_place(cx: &mut TestAppContext) {
    let mut by_status = settings("10");
    by_status.filter = Some("ORDER BY status".into());
    let mut part = subtask(2, 1, DOING);
    part.fields["status"] = status(DOING).json;
    let story = item(1, TO_DO, json!({"status": status(TO_DO).json}));
    let mut app = open_with(cx, by_status, vec![story, part]);
    app.click("subtasks");
    for to in ["subtask-AB-2", "card-AB-1"] {
        let to = near(&mut app, to, 2.);
        pick(&mut app, "subtask-AB-2");
        release(&mut app, to);
        assert!(edits(&mut app).is_empty(), "{:?}", edits(&mut app));
        app.wait(Duration::from_secs(1));
    }
    // Beside that card it is a move to the status of the column.
    let to = column(&mut app, TO_DO);
    pick(&mut app, "subtask-AB-2");
    release(&mut app, to);
    assert_eq!(moved_to(&edits(&mut app)[0]), Some("0"));
}

#[gpui_kit::test]
fn last_sub_task_from_the_menu(cx: &mut TestAppContext) {
    let mut app = family(cx);
    for id in [2, 3] {
        assert!(!has_label(&mut app, "All sub-tasks of AB-1 are done"));
        let to = transition("3", "Done", DONE, false);
        with(&mut app, |shell, window, cx| {
            shell.move_to(id, to, None, window, cx)
        });
    }
    assert!(has_label(&mut app, "All sub-tasks of AB-1 are done"));
}

#[gpui_kit::test]
fn last_sub_task(cx: &mut TestAppContext) {
    let mut app = family(cx);
    let to = column(&mut app, DONE);
    let title = "All sub-tasks of AB-1 are done";
    let asks = |app: &mut TestApp| has_label(app, title);
    pick(&mut app, "subtask-AB-2");
    release(&mut app, to);
    assert!(!asks(&mut app));
    app.wait(Duration::from_secs(1));
    pick(&mut app, "subtask-AB-3");
    release(&mut app, to);
    assert!(asks(&mut app));
    click_label(&mut app, "Move to Done");
    app.wait(Duration::from_secs(1));
    assert_eq!(cards(&mut app), [vec![5], vec![], vec![1]]);
    let all = edits(&mut app);
    assert_eq!((all.len(), all[2].item), (3, 1), "{all:?}");
}

/// The question waits until the hand is empty, and only comes when it is still true.
#[gpui_kit::test]
fn last_sub_task_during_a_drag(cx: &mut TestAppContext) {
    let title = "All sub-tasks of AB-1 are done";
    let done = || transition("3", "Done", DONE, false);
    let mut app = family(cx);
    with(&mut app, |shell, window, cx| {
        shell.move_to(2, done(), None, window, cx)
    });
    pick(&mut app, "card-AB-5");
    with(&mut app, |shell, window, cx| {
        shell.move_to(3, done(), None, window, cx)
    });
    app.wait(Duration::from_secs(1));
    assert!(!has_label(&mut app, title));
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    assert!(has_label(&mut app, title));
    click_label(&mut app, "Leave it");
    app.wait(Duration::from_secs(1));

    let doing = transition("2", "Doing", DOING, false);
    with(&mut app, |shell, window, cx| {
        shell.move_to(3, doing, None, window, cx)
    });
    pick(&mut app, "card-AB-5");
    with(&mut app, |shell, window, cx| {
        shell.move_to(3, done(), None, window, cx)
    });
    let to_do = transition("1", "To do", TO_DO, false);
    with(&mut app, |shell, window, cx| {
        shell.move_to(3, to_do, None, window, cx)
    });
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    assert!(!has_label(&mut app, title));
}

#[gpui_kit::test]
fn parent_that_cant_follow(cx: &mut TestAppContext) {
    let mut app = family(cx);
    know(&mut app, 1, &everywhere()[..2]);
    let to = column(&mut app, DONE);
    for id in ["subtask-AB-2", "subtask-AB-3"] {
        pick(&mut app, id);
        release(&mut app, to);
        app.wait(Duration::from_secs(1));
    }
    assert_eq!(edits(&mut app).len(), 2);
    assert!(!has_label(&mut app, "All sub-tasks of AB-1 are done"));
}

fn many(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=60).map(|id| item(id, TO_DO, json!({"status": status(TO_DO).json})));
    open_with(cx, settings("10"), items.collect())
}

/// How far a column is scrolled, and the board sideways.
fn scrolled(app: &mut TestApp) -> (usize, Pixels) {
    let area = area(app);
    app.cx.read(|cx| area.read(cx).scrolled())
}

#[gpui_kit::test]
fn edges_scroll(cx: &mut TestAppContext) {
    let mut app = many(cx);
    let (low, middle) = (column(&mut app, TO_DO), near(&mut app, "card-AB-3", 0.));
    pick(&mut app, "card-AB-3");
    // A few frames in the middle do nothing.
    hold_at(&mut app, middle);
    app.peek(|_, _| {});
    assert_eq!(scrolled(&mut app).0, 0);
    hold_at(&mut app, low + point(px(0.), px(110.)));
    // Until the end of the column, and then it stops asking for frames.
    app.peek(|_, _| {});
    assert!(scrolled(&mut app).0 > 40);
    release(&mut app, low + point(px(0.), px(110.)));
    assert_eq!(cards(&mut app)[TO_DO].last(), Some(&3));
}

#[gpui_kit::test]
fn edges_scroll_sideways(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let window = app.handle;
    let narrow = gpui_kit::size(px(760.), px(800.));
    app.cx.simulate_window_resize(window, narrow);
    app.settle();
    pick(&mut app, "card-AB-1");
    hold_at(&mut app, point(px(755.), px(400.)));
    app.peek(|_, _| {});
    let now = scrolled(&mut app).1;
    assert!(now < px(-100.), "{now:?}");
    release(&mut app, point(px(700.), px(500.)));
    assert_eq!(cards(&mut app)[DONE], [1]);
}

fn wheel(app: &mut TestApp, at: Point<Pixels>, by: f32) {
    let wheel = gpui_kit::ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(by))),
        ..Default::default()
    };
    app.window(|window, cx| {
        window.dispatch_event(gpui_kit::PlatformInput::Scroll(wheel), cx);
    });
    app.settle();
}

#[gpui_kit::test]
fn wheel_during_a_drag(cx: &mut TestAppContext) {
    let mut app = many(cx);
    let at = near(&mut app, "card-AB-4", 0.);
    pick(&mut app, "card-AB-1");
    hold_at(&mut app, at);
    for _ in 0..10 {
        wheel(&mut app, at, -150.);
    }
    let top = scrolled(&mut app).0;
    assert!(top > 5, "{top}");
    assert!(is_held(&mut app));
    release(&mut app, at);
    let all = cards(&mut app).swap_remove(TO_DO);
    let now = all.iter().position(|id| *id == 1).unwrap();
    assert!(now > 10, "{now}");
}

#[gpui_kit::test]
fn change_during_a_drag(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let said = said(&mut app);
    let save = |app: &mut TestApp, item: WorkItem| {
        let id = item.id;
        store(app, |store| store.save_work_items(&[item]).unwrap());
        news(app, changed(&[id]));
    };
    pick(&mut app, "card-AB-3");
    // Another card comes in on top, and waits.
    let new = json!({"status": status(TO_DO).json, RANK: "0|000000"});
    save(&mut app, item(7, TO_DO, new));
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);
    let to = near(&mut app, "card-AB-1", -10.);
    release(&mut app, to);
    assert_eq!(cards(&mut app)[TO_DO], [7, 3, 1, 2]);
    assert_eq!(placed(&edits(&mut app)[0]), Some(Place::Before(1)));

    // The same status again is no reason to stop.
    app.wait(Duration::from_secs(1));
    pick(&mut app, "card-AB-2");
    let same = json!({"status": status(TO_DO).json, "summary": "Better words"});
    save(&mut app, item(2, TO_DO, same));
    assert!(is_held(&mut app));
    assert!(said.borrow().is_empty());
    // Someone else moves it.
    save(
        &mut app,
        item(2, DOING, json!({"status": status(DOING).json})),
    );
    assert!(!is_held(&mut app));
    assert_eq!(cards(&mut app)[DOING], [2, 4, 5, 6]);
    let text = "AB-2 changed while you moved it. Nothing was saved.";
    assert_eq!(said.take(), [text]);
    let to = column(&mut app, DONE);
    release(&mut app, to);
    assert_eq!(edits(&mut app).len(), 1);

    // Someone deletes it, and before that another card.
    app.wait(Duration::from_secs(1));
    pick(&mut app, "card-AB-1");
    let delete = |app: &mut TestApp, id: u64| {
        store(app, |store| store.remove_work_items(&[id]).unwrap());
        news(app, changed(&[id]));
    };
    delete(&mut app, 3);
    assert!(is_held(&mut app));
    delete(&mut app, 1);
    assert!(!is_held(&mut app));
    let text = "AB-1 changed while you moved it. Nothing was saved.";
    assert_eq!(said.take(), [text]);
    assert_eq!(cards(&mut app)[TO_DO], [7]);
}

#[gpui_kit::test]
fn escape_puts_it_back(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let to = column(&mut app, DONE);
    pick(&mut app, "card-AB-1");
    hold_at(&mut app, to);
    press(&mut app, "escape");
    assert!(!is_held(&mut app));
    // The button is still down.
    hold_at(&mut app, to + point(px(30.), px(0.)));
    assert!(!is_held(&mut app));
    release(&mut app, to);
    app.wait(Duration::from_secs(1));

    app.window(|window, _| window.activate_window());
    app.settle();
    pick(&mut app, "card-AB-1");
    let window = app.handle;
    gpui_kit::VisualTestContext::from_window(window, app.cx).deactivate_window();
    app.settle();
    assert!(!is_held(&mut app));
    assert!(edits(&mut app).is_empty());
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);
}

#[gpui_kit::test]
fn takes_a_waiting_move_back(cx: &mut TestAppContext) {
    let mut app = six(cx);
    let (doing, to_do) = (column(&mut app, DOING), column(&mut app, TO_DO));
    know(&mut app, 3, &everywhere()[1..]);
    pick(&mut app, "card-AB-3");
    release(&mut app, column_top(doing));
    app.wait(Duration::from_secs(1));
    pick(&mut app, "card-AB-3");
    release(&mut app, to_do);
    let all = edits(&mut app);
    assert!(all.iter().all(|edit| moved_to(edit).is_none()), "{all:?}");
    assert_eq!(cards(&mut app)[TO_DO], [1, 2, 3]);
}

fn column_top(at: Point<Pixels>) -> Point<Pixels> {
    point(at.x, px(200.))
}

#[gpui_kit::test]
fn top_and_bottom(cx: &mut TestAppContext) {
    let mut app = six(cx);
    app.window(|window, cx| window.right_click("card-AB-2", cx));
    app.settle();
    click_label(&mut app, "Move to top");
    assert_eq!(cards(&mut app)[TO_DO], [2, 1, 3]);
    assert_eq!(placed(&edits(&mut app)[0]), Some(Place::Before(1)));
    app.wait(Duration::from_secs(1));
    // With the keyboard, on the selected card.
    app.click("card-AB-2");
    press(&mut app, "s");
    press(&mut app, "b");
    assert_eq!(cards(&mut app)[TO_DO], [1, 3, 2]);
    press(&mut app, "s");
    press(&mut app, "t");
    assert_eq!(cards(&mut app)[TO_DO], [2, 1, 3]);
    // Already there.
    let before = edits(&mut app).len();
    press(&mut app, "s");
    press(&mut app, "t");
    assert_eq!(edits(&mut app).len(), before);
}

#[gpui_kit::test]
fn ranked_by_jiras_answer(cx: &mut TestAppContext) {
    let items = (1..=3).map(|id| {
        let old = json!({"status": status(TO_DO).json, "updated": "2026-12-01T10:00:00.000+0000"});
        item(id, TO_DO, old)
    });
    let mut hidden = settings("10");
    hidden.filter = None;
    let mut app = open_with(cx, hidden, items.collect());
    store(&mut app, |store| {
        let (ids, at) = (vec![1, 2, 3], Utc::now());
        let answer = (String::new(), Answer::Ids { ids, at });
        store.save_answers("10", &[answer]).unwrap();
    });
    news(&mut app, SyncEvent::BoardChanged { id: "10".into() });
    let to = near(&mut app, "card-AB-1", -10.);
    pick(&mut app, "card-AB-3");
    release(&mut app, to);
    assert_eq!(cards(&mut app)[TO_DO], [3, 1, 2]);
}

/// Every status of its form takes it, and a drag goes on when Jira gives it its key.
#[gpui_kit::test]
fn drag_a_new_one(cx: &mut TestAppContext) {
    use crate::create::tests::{is_made, know, make, may_create, story};
    let mut app = six(cx);
    store(&mut app, |store| know(store, "1", story(), &may_create()));
    let id = make(&mut app, "Paint the shed");
    let label = "New Paint the shed";
    let to = column(&mut app, DONE);
    let take = |app: &mut TestApp, label: &str| {
        let at = app.window(|window, _| window.find_by_label(label).bounds().center());
        app.window(|window, cx| {
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_move(at + point(px(4.), px(0.)), Some(MouseButton::Left), cx);
        });
        app.settle();
    };
    take(&mut app, label);
    hold_at(&mut app, to);
    assert!(parts(&mut app).is_empty());
    release(&mut app, to);
    assert_eq!(cards(&mut app)[DONE], [id]);
    // Until the picture of it landed.
    app.wait(Duration::from_secs(1));
    let to = column(&mut app, DOING);
    take(&mut app, label);
    let real = item(9, TO_DO, json!({"status": status(TO_DO).json}));
    is_made(&mut app, id, real);
    release(&mut app, to);
    assert_eq!(cards(&mut app)[DOING].last(), Some(&9));
}
