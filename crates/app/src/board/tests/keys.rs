//! The board from the keyboard.

use super::*;
use crate::shortcuts::spoken;

fn selected(app: &mut TestApp) -> Option<u64> {
    let area = area(app);
    app.cx
        .read(|cx| area.read(cx).open.as_ref().unwrap().selection.last())
}

fn select(app: &mut TestApp, id: u64) {
    area(app).update(app.cx, |area, cx| area.select(Some(id), cx));
    app.settle();
}

/// The card is on the screen, and whole.
fn check_in_view(app: &mut TestApp, id: u64) {
    app.window(|window, _| {
        let board = window.find("board").bounds();
        let card = window.find(format!("card-AB-{id}"));
        let at = card.bounds();
        assert!(card.visible(), "{id}");
        assert!(at.top() >= board.top(), "{id}: {at:?} {board:?}");
        assert!(at.bottom() <= board.bottom(), "{id}: {at:?} {board:?}");
        assert!(at.left() >= board.left(), "{id}: {at:?} {board:?}");
        assert!(at.right() <= board.right(), "{id}: {at:?} {board:?}");
    });
}

fn focused(app: &mut TestApp, id: &'static str) -> bool {
    app.window(|window, _| window.find(id).focused() == Some(true))
}

fn few() -> Vec<WorkItem> {
    vec![
        item(1, TO_DO, json!({})),
        item(2, TO_DO, json!({})),
        item(3, DOING, json!({})),
        item(4, DONE, json!({})),
    ]
}

fn has_sidebar(app: &mut TestApp) -> bool {
    is_on_screen(app, "boards")
}

#[gpui_kit::test]
fn every_shortcut_works(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), few());
    // A Mac has its own signs for these.
    let next = format!("Next card: J or {}", spoken("down"));
    let strike = format!("Strikethrough: {}", spoken("secondary-shift-s"));
    // Right after the start, and with the panel open.
    for panel in [false, true] {
        if panel {
            app.click("view-settings");
        }
        for (key, now) in [
            ("j", 1),
            ("j", 2),
            ("k", 1),
            ("down", 2),
            ("up", 1),
            ("n", 3),
            ("right", 4),
            ("p", 3),
            ("left", 1),
        ] {
            press(&mut app, key);
            assert_eq!(selected(&mut app), Some(now), "{key}");
            assert!(focused(&mut app, "board"), "{key}");
        }
        press(&mut app, "[");
        assert!(!has_sidebar(&mut app));
        press(&mut app, "[");
        assert!(has_sidebar(&mut app));
        press(&mut app, "?");
        assert!(has_label(&mut app, &next));
        assert!(has_label(&mut app, &strike));
        press(&mut app, "escape");
        assert!(!has_label(&mut app, &next));
        // Escape closed only the dialog. Now the panel, and then the selection.
        assert_eq!(is_on_screen(&mut app, "settings-panel"), panel);
        if panel {
            press(&mut app, "escape");
            assert!(!is_on_screen(&mut app, "settings-panel"));
            assert!(focused(&mut app, "view-settings"));
        }
        assert_eq!(selected(&mut app), Some(1));
        press(&mut app, "escape");
        assert_eq!(selected(&mut app), None);
    }
}

#[gpui_kit::test]
fn typing_is_typing(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), few());
    select(&mut app, 1);
    let keys = ["j", "k", "n", "p", "s", "[", "?", "down", "left"];

    // In a text field. Escape goes back to the board, and does nothing else.
    app.click("search-board");
    for key in keys {
        press(&mut app, key);
    }
    assert_eq!(view(&mut app).filters.text, "jknps[?");
    assert!(has_sidebar(&mut app));
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    // Everything was filtered away while typing, and the selection with it.
    select(&mut app, 1);
    press(&mut app, "escape");
    assert_eq!(selected(&mut app), Some(1));
    assert!(focused(&mut app, "board"));

    // Without cards it stays in the field, because there is nothing to go to.
    app.click("search-board");
    for key in ["z", "z", "z", "escape"] {
        press(&mut app, key);
    }
    assert!(!focused(&mut app, "board"));
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    select(&mut app, 1);
    press(&mut app, "escape");
    assert!(focused(&mut app, "board"));

    // In a menu, a list and a dialog.
    app.click("account");
    for key in keys {
        press(&mut app, key);
    }
    assert!(has_label(&mut app, "Sign out") && has_sidebar(&mut app));
    press(&mut app, "escape");
    assert_eq!(selected(&mut app), Some(1));
    press(&mut app, "?");
    for key in keys {
        press(&mut app, key);
    }
    press(&mut app, "escape");
    assert!(!has_label(&mut app, "Next card: J or Down"));
    assert!(has_sidebar(&mut app));
    assert_eq!(selected(&mut app), Some(1));
    // And back where it was.
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(2));
}

#[gpui_kit::test]
fn moves_through_a_long_column(cx: &mut TestAppContext) {
    let mut items: Vec<_> = (1..=60).map(|id| item(id, TO_DO, json!({}))).collect();
    items.extend((101..=160).map(|id| item(id, DOING, json!({}))));
    let mut app = start(cx, settings("10"), items);
    for id in 1..=15 {
        press(&mut app, "j");
        assert_eq!(selected(&mut app), Some(id));
        check_in_view(&mut app, id);
    }
    // The other column is still at its top, so the card next to this one isn't its 30th.
    let top = |app: &mut TestApp, id: u64| {
        app.window(|window, _| window.find(format!("card-AB-{id}")).bounds().top())
    };
    let before = top(&mut app, 15);
    press(&mut app, "n");
    let beside = selected(&mut app).unwrap();
    assert!((103..=112).contains(&beside), "{beside}");
    assert!((top(&mut app, beside) - before).abs() < px(100.));
    check_in_view(&mut app, beside);
    press(&mut app, "p");
    let back = selected(&mut app).unwrap();
    assert!((14..=15).contains(&back), "{back}");
    for id in (1..back).rev() {
        press(&mut app, "k");
        assert_eq!(selected(&mut app), Some(id));
        check_in_view(&mut app, id);
    }
    // At an end nothing happens.
    press(&mut app, "k");
    press(&mut app, "p");
    assert_eq!(selected(&mut app), Some(1));
    // Someone scrolled away. The next key brings the card back.
    scroll_to(&mut app, TO_DO, 40, 0.);
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(2));
    check_in_view(&mut app, 2);
}

#[gpui_kit::test]
fn moves_through_lanes(cx: &mut TestAppContext) {
    let mut items = Vec::new();
    for (who, from) in [("a", 1), ("b", 21), ("c", 41)] {
        items.extend((from..from + 7).map(|id| item(id, TO_DO, person(who, who))));
    }
    // Only Bo has something in progress, and only Cy has something done.
    items.push(item(90, DOING, person("b", "b")));
    items.push(item(91, DONE, person("c", "c")));
    let mut app = start(cx, settings("10"), items);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);

    let all: Vec<u64> = (1..=7).chain(21..=27).chain(41..=47).collect();
    for id in &all {
        press(&mut app, "j");
        assert_eq!(selected(&mut app), Some(*id));
        check_in_view(&mut app, *id);
    }
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(47));
    for id in all.iter().rev().skip(1) {
        press(&mut app, "k");
        assert_eq!(selected(&mut app), Some(*id));
        check_in_view(&mut app, *id);
    }
    // The first card of a lane comes with the title of the lane.
    app.window(|window, _| assert!(window.find("lane-a").visible()));

    // Beside it is nothing, so the nearest lane has the next card. From there it stays in Bo's.
    press(&mut app, "n");
    assert_eq!(selected(&mut app), Some(90));
    check_in_view(&mut app, 90);
    press(&mut app, "p");
    assert_eq!(selected(&mut app), Some(21));

    // Collapsed lanes and columns are skipped.
    change_view(&mut app, |view| {
        view.collapsed_lanes = vec![lanes::key(Swimlanes::Assignee, "b")];
        view.collapsed_columns = vec!["In progress".into()];
    });
    select(&mut app, 7);
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(41));
    press(&mut app, "k");
    assert_eq!(selected(&mut app), Some(7));
    press(&mut app, "n");
    assert_eq!(selected(&mut app), Some(91));
    // The selected card is in a column or lane that someone collapses. The keys go on from there.
    select(&mut app, 90);
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(91));
    select(&mut app, 25);
    press(&mut app, "k");
    assert_eq!(selected(&mut app), Some(7));
}

#[gpui_kit::test]
fn columns_come_into_view(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), few());
    app.cx
        .simulate_window_resize(app.handle, size(px(720.), px(480.)));
    for lanes in [Swimlanes::None, Swimlanes::Priority] {
        change_view(&mut app, |view| view.swimlanes = lanes);
        select(&mut app, 1);
        // The panel, which takes the place of the board here.
        press(&mut app, "escape");
        for (key, id) in [("n", 3), ("n", 4), ("p", 3), ("p", 1)] {
            press(&mut app, key);
            assert_eq!(selected(&mut app), Some(id));
            check_in_view(&mut app, id);
        }
    }
}

#[gpui_kit::test]
fn selection_follows_the_card(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), few());
    select(&mut app, 1);
    let mut moved = item(1, DOING, json!({}));
    moved.updated += TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[moved]).unwrap());
    news(&mut app, changed(&[1]));
    assert_eq!(cards(&mut app)[DOING], [1, 3]);
    assert_eq!(selected(&mut app), Some(1));
    // It goes, and the next one is selected.
    change_view(&mut app, |view| view.filters.text = "item 3".into());
    assert_eq!(selected(&mut app), Some(3));
    change_view(&mut app, |view| view.filters.text = "item 4".into());
    assert_eq!(selected(&mut app), Some(4));
    change_view(&mut app, |view| view.filters.text = "nothing".into());
    assert_eq!(selected(&mut app), None);
}

/// Cards that were never drawn have a guessed height.
#[gpui_kit::test]
fn jumps_past_cards_not_seen_yet(cx: &mut TestAppContext) {
    let mut items: Vec<_> = (1..=60).map(|id| item(id, TO_DO, json!({}))).collect();
    items.push(item(90, DOING, person("j", "j")));
    let mut app = start(cx, settings("10"), items);
    for at in [42, 7, 55, 20] {
        select(&mut app, at);
        scroll_to(&mut app, TO_DO, 0, 0.);
        press(&mut app, "j");
        assert_eq!(selected(&mut app), Some(at + 1));
        check_in_view(&mut app, at + 1);
    }

    // Ten lanes, and only the last one has something in progress.
    let lanes = (0..10u64).flat_map(|lane| {
        let who = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"][lane as usize];
        (1..=6).map(move |id| item(lane * 6 + id, TO_DO, person(who, who)))
    });
    let lanes: Vec<_> = lanes
        .map(|mut item| {
            item.updated += TimeDelta::seconds(9);
            item
        })
        .collect();
    store(&mut app, |store| store.save_work_items(&lanes).unwrap());
    let all: Vec<u64> = (1..=60).collect();
    news(&mut app, changed(&all));
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    select(&mut app, 1);
    for (key, id) in [("n", 90), ("p", 55), ("k", 54), ("j", 55)] {
        press(&mut app, key);
        assert_eq!(selected(&mut app), Some(id));
        check_in_view(&mut app, id);
    }
}

#[gpui_kit::test]
fn you_see_where_the_keyboard_is(cx: &mut TestAppContext) {
    let items = (1..=60).map(|id| item(id, TO_DO, json!({})));
    let mut app = start(cx, settings("10"), items.collect());
    app.window(|window, _| window.activate_window());
    press(&mut app, "j");
    scroll_to(&mut app, TO_DO, 40, 0.);
    press(&mut app, "tab");
    press(&mut app, "shift-tab");
    assert!(focused(&mut app, "board"));
    check_in_view(&mut app, 1);
}

#[gpui_kit::test]
fn sub_tasks_from_the_keyboard(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, json!({})), subtask(2, 1, TO_DO)];
    let mut app = start(cx, settings("10"), items);
    press(&mut app, "j");
    // Past the button that collapses the column.
    for key in ["tab", "tab", "enter", "tab", "enter"] {
        press(&mut app, key);
    }
    assert_eq!(selected(&mut app), Some(2));
    assert!(focused(&mut app, "board"));
}

#[gpui_kit::test]
fn goes_on_from_a_click(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({})),
        subtask(2, 1, TO_DO),
        item(3, TO_DO, json!({})),
    ];
    let mut app = start(cx, settings("10"), items);
    // Also from a sub-task, and after typing.
    app.click("subtasks");
    app.click("search-board");
    app.click("subtask-AB-2");
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(3));
    press(&mut app, "k");
    assert_eq!(selected(&mut app), Some(1));
    app.click("search-board");
    app.click("card-AB-3");
    press(&mut app, "k");
    assert_eq!(selected(&mut app), Some(1));
}

// A Mac has signs for these keys, such as ⌘.
#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn dialog_lists_them(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), few());
    press(&mut app, "?");
    let labels = |app: &mut TestApp| -> Vec<String> {
        app.window(|window, _| {
            let lines = window.find_all_by_role(Role::ListItem);
            let labels = lines.iter().filter_map(ElementSnapshot::label);
            let labels = labels.filter(|label| !label.starts_with("AB-"));
            labels.map(String::from).collect()
        })
    };
    let all = [
        "Search and commands: / or Ctrl+K or Alt+Shift+Z",
        "Create work item: C",
        "Show or hide the sidebar: [ or Ctrl+[",
        "Keyboard shortcuts: ? or Ctrl+?",
        "Back: Alt+Left",
        "Forward: Alt+Right",
        "Close what is on top: Esc",
        "Attach what you copied: Ctrl+V",
        "New tab: Ctrl+T",
        "Close tab: Ctrl+W",
        "Open the tab again that you closed: Ctrl+Shift+T",
        "Open what the keyboard is on in a tab: Ctrl+Enter",
        "Next tab: Ctrl+Tab or Ctrl+Page Down",
        "Previous tab: Ctrl+Shift+Tab or Ctrl+Page Up",
        "Move the tab one place earlier: Ctrl+Shift+Page Up",
        "Move the tab one place later: Ctrl+Shift+Page Down",
        "Search tabs: Ctrl+Shift+A",
        "Go to tab 1: Ctrl+1",
        "Go to tab 2: Ctrl+2",
        "Go to tab 3: Ctrl+3",
        "Go to tab 4: Ctrl+4",
        "Go to tab 5: Ctrl+5",
        "Go to tab 6: Ctrl+6",
        "Go to tab 7: Ctrl+7",
        "Go to tab 8: Ctrl+8",
        "Go to the last tab: Ctrl+9",
        "Next row: Down",
        "Previous row: Up",
        "First row: Home",
        "Last row: End",
        "Open what the keyboard is on: Enter",
        "Star the row: S or Space",
        "Hide the boards of a space: Left",
        "Show the boards of a space: Right",
        "Go to backlog: 1",
        "Go to board: 2",
        "Go to reports: 3",
        "Go to summary: 4",
        "Go to timeline: 5",
        "Go to calendar: 6",
        "Go to list: 7",
        "Go to releases: 8",
        "Go to components: 9",
        "Next card: J or Down",
        "Previous card: K or Up",
        "Select the next card too: Shift+J or Shift+Down",
        "Select the previous card too: Shift+K or Shift+Up",
        "Open the selected work item: O or Enter",
        "Next column: N or Right",
        "Previous column: P or Left",
        "Assign: A",
        "Assign to me: I",
        "Edit labels: L",
        "Comment: M",
        "Log time: Q",
        "Watch or stop watching: W",
        "Edit description: E",
        "Move to top: S then T",
        "Move to bottom: S then B",
        "Filter on any field: Shift+F",
        "More actions for a card: Shift+F10",
        "Show or hide epics: E",
        "Show or hide versions: V",
        "Change the cell: Enter",
        "Select the row: Space",
        "Open the row: Right",
        "Close the row: Left",
        "Select everything: Ctrl+A",
        "Copy the selected rows: Ctrl+C",
        "Menu of the column: Alt+Down",
        "Go to today: T",
        "Next month: Page Down",
        "Previous month: Page Up",
        "Go to today: T",
        "Weeks: W",
        "Months: M",
        "Quarters: Q",
        "Years: Y",
        "Choose a period: X",
        "Move the bar a day earlier: Shift+Left",
        "Move the bar a day later: Shift+Right",
        "End a day earlier: Alt+Left",
        "End a day later: Alt+Right",
        "Scroll to earlier days: Left",
        "Scroll to later days: Right",
        "Open the work item of the bar: Enter",
        "Mark as read or unread: U",
        "Undo a change in a plan: Ctrl+Z",
        "Search a plan: Ctrl+F",
        "Add a column to a plan: A",
        "Review the changes of a plan: R",
    ];
    let editor = crate::editor::SHORTCUTS.len() + crate::editor::PAGE_SHORTCUTS.len();
    let listed = labels(&mut app);
    let (ours, of_editor) = listed.split_at(all.len());
    assert_eq!(ours, all);
    assert_eq!(of_editor.len(), editor);
    assert!(of_editor.contains(&"Strikethrough: Ctrl+Shift+S".to_string()));

    // Off leaves the keys that nobody types, also after a restart.
    app.click("use-shortcuts");
    assert_eq!(labels(&mut app).len(), 59 + editor);
    press(&mut app, "escape");
    for _ in 0..2 {
        for key in ["j", "n", "[", "?"] {
            press(&mut app, key);
        }
        assert_eq!(selected(&mut app), None);
        assert!(has_sidebar(&mut app));
        assert!(!has_label(&mut app, "Next card: Down"));
        press(&mut app, "down");
        assert_eq!(selected(&mut app), Some(1));
        app.restart();
    }

    // Without the `?` it is still in the menu.
    app.click("account");
    click_label(&mut app, "Keyboard shortcuts");
    assert!(has_label(&mut app, "Next card: Down"));
    app.click("use-shortcuts");
    press(&mut app, "escape");
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(1));
}

#[gpui_kit::test]
fn tab_order(cx: &mut TestAppContext) {
    let items = vec![
        item(1, TO_DO, json!({})),
        subtask(2, 1, TO_DO),
        item(3, TO_DO, json!({})),
        subtask(4, 3, TO_DO),
    ];
    let mut app = start(cx, settings("10"), items);
    app.sync_says(SyncEvent::Offline);
    app.click("view-settings");
    press(&mut app, "escape");
    app.click("view-settings");
    select(&mut app, 3);
    // From the very start, until it's round.
    let everything = app.shell().update(app.cx, |shell, _| shell.focus().clone());
    app.window(|window, cx| everything.focus(window, cx));
    let mut order: Vec<String> = Vec::new();
    loop {
        press(&mut app, "tab");
        let at = app.window(|window, _| {
            let all = window.elements();
            // Of some things in the panel, a test can't see the focus. Then it finds the panel.
            let all = all.iter();
            let all = all.filter(|it| it.try_focused() == Ok(Some(true)));
            // The deepest one, because what is around it has the focus too.
            let deepest = all.max_by_key(|it| it.path().len());
            deepest.map(|it| it.path().last().unwrap().to_string())
        });
        let at = at.expect("the focus is somewhere you can see");
        if order.first() == Some(&at) || order.len() > 70 {
            break;
        }
        order.push(at);
    }
    let place = |id: &str| {
        let at = order.iter().position(|it| it == id);
        at.unwrap_or_else(|| panic!("{id} in {order:?}"))
    };
    let expected = [
        "account",
        "boards",
        "toggle-sidebar",
        "input-state",
        "view-settings",
        "board",
        "subtasks",
        "close-settings",
        "watchers",
        "share-item",
        "close-panel",
        "status",
        "assignee",
        "sync-again",
    ];
    let places: Vec<_> = expected.iter().map(|id| place(id)).collect();
    assert!(places.is_sorted(), "{order:?}");
    // The list of boards and the cards are one stop, and only the selected card has more.
    assert_eq!(order.iter().filter(|it| *it == "subtasks").count(), 1);
    assert!(!order.iter().any(|it| it.starts_with("star-")));
}

/// The keyboard never ends up nowhere, because then no shortcut works.
#[gpui_kit::test]
fn focus_is_never_lost(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), few());
    // What had the focus goes away: a field, the list of boards, and a button in the panel.
    app.click("view-settings");
    app.click("close-settings");
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(1));
    app.click("board-spaces-10");
    press(&mut app, "[");
    press(&mut app, "j");
    assert_eq!(selected(&mut app), Some(2));
    press(&mut app, "[");
    assert!(has_sidebar(&mut app));
}

/// The next card is in a lane above that was never drawn.
#[gpui_kit::test]
fn goes_up_to_a_lane_not_seen_yet(cx: &mut TestAppContext) {
    let mut items = Vec::new();
    for lane in 0..12u64 {
        let who = format!("p{lane:02}");
        let mut add = |from: u64, status| {
            let ids = from..from + 6;
            items.extend(ids.map(|id| item(lane * 20 + id, status, person(&who, &who))));
        };
        add(1, TO_DO);
        if lane == 5 || lane == 11 {
            add(11, DOING);
        }
    }
    let mut app = start(cx, settings("10"), items);
    change_view(&mut app, |view| view.swimlanes = Swimlanes::Assignee);
    let area = area(&mut app);
    app.cx.read(|cx| {
        let lanes = &area.read(cx).open.as_ref().unwrap().lanes;
        lanes.list.scroll_to(ListOffset {
            item_ix: lanes.cards_row(11).unwrap(),
            offset_in_item: px(0.),
        });
    });
    app.click("card-AB-231");
    for (key, id) in [("k", 116), ("j", 231), ("k", 116), ("p", 106)] {
        press(&mut app, key);
        assert_eq!(selected(&mut app), Some(id));
        check_in_view(&mut app, id);
    }
}

/// It starts at the top of the view, and doesn't jump up and down.
#[gpui_kit::test]
fn a_card_higher_than_the_view(cx: &mut TestAppContext) {
    let who = |mut item: WorkItem| {
        item.fields["assignee"] = json!({"accountId": "a", "displayName": "a"});
        item
    };
    let mut items: Vec<_> = (1..=4).map(|id| who(item(id, TO_DO, json!({})))).collect();
    items.extend((101..=160).map(|id| who(subtask(id, 2, TO_DO))));
    let mut app = start(cx, settings("10"), items);
    let area = area(&mut app);
    area.update(app.cx, |area, _| {
        area.open.as_mut().unwrap().expanded.insert(2);
    });
    for lanes in [Swimlanes::None, Swimlanes::Assignee] {
        change_view(&mut app, |view| view.swimlanes = lanes);
        select(&mut app, 1);
        press(&mut app, "j");
        assert_eq!(selected(&mut app), Some(2));
        let at = |app: &mut TestApp| {
            app.window(|window, _| {
                let board = window.find("board").bounds().top();
                let card = window.find("card-AB-2").bounds();
                (card.top() - board, card.bottom() - board)
            })
        };
        let was = at(&mut app);
        assert!(was.0 >= px(0.) && was.0 < px(80.), "{was:?}");
        app.window(|_, _| {});
        assert_eq!(at(&mut app), was);
        assert_eq!(app.cx.read(|cx| area.read(cx).revealing), 0);
    }
}

#[gpui_kit::test]
fn sub_tasks_come_into_view(cx: &mut TestAppContext) {
    let who = |mut item: WorkItem| {
        item.fields["assignee"] = json!({"accountId": "a", "displayName": "a"});
        item
    };
    let mut items: Vec<_> = (1..=30).map(|id| who(item(id, TO_DO, json!({})))).collect();
    for parent in 1..=30 {
        let ids = 1000 + parent * 10..1006 + parent * 10;
        items.extend(ids.map(|id| who(subtask(id, parent, TO_DO))));
    }
    let mut app = start(cx, settings("10"), items);
    app.cx
        .simulate_window_resize(app.handle, size(px(1280.), px(884.)));
    for (lanes, card) in [(Swimlanes::None, 12), (Swimlanes::Assignee, 20)] {
        change_view(&mut app, |view| view.swimlanes = lanes);
        area(&mut app).update(app.cx, |area, _| {
            area.open.as_mut().unwrap().expanded = [card].into();
        });
        select(&mut app, card);
        // The panel, which makes the board narrower.
        press(&mut app, "escape");
        // At the end of the view, with its sub-tasks below that.
        press(&mut app, "k");
        press(&mut app, "j");
        if lanes == Swimlanes::None {
            scroll_to(&mut app, TO_DO, card as usize - 7, 0.);
        }
        let last = format!("subtask-AB-{}", 1000 + card * 10 + 5);
        let has_focus = |app: &mut TestApp| {
            app.window(|window, _| window.find(last.clone()).focused() == Some(true))
        };
        let mut tabs = 0;
        while !has_focus(&mut app) {
            press(&mut app, "tab");
            tabs += 1;
            assert!(tabs < 15, "{lanes:?}");
        }
        app.window(|window, _| {
            let board = window.find("board").bounds();
            let row = window.find(last.clone()).bounds();
            assert!(row.bottom() <= board.bottom(), "{row:?} {board:?}");
            assert!(row.top() >= board.top(), "{row:?} {board:?}");
        });
        press(&mut app, "enter");
        assert_eq!(selected(&mut app), Some(1000 + card * 10 + 5));
    }
}

#[gpui_kit::test]
fn coming_back_to_the_window_scrolls_nothing(cx: &mut TestAppContext) {
    let items = (1..=60).map(|id| item(id, TO_DO, json!({})));
    let mut app = start(cx, settings("10"), items.collect());
    app.window(|window, _| window.activate_window());
    press(&mut app, "j");
    scroll_to(&mut app, TO_DO, 40, 0.);
    let was = scroll_top(&mut app, TO_DO);
    gpui_kit::VisualTestContext::from_window(app.handle, app.cx).deactivate_window();
    app.settle();
    app.window(|window, _| window.activate_window());
    app.settle();
    app.window(|_, _| {});
    assert_eq!(scroll_top(&mut app, TO_DO), was);
}

#[gpui_kit::test]
fn selects_no_hidden_card(cx: &mut TestAppContext) {
    let mut app = start(cx, settings("10"), few());
    change_view(&mut app, |view| {
        view.collapsed_columns = vec!["In progress".into()];
    });
    select(&mut app, 1);
    change_view(&mut app, |view| view.filters.text = "item 4".into());
    assert_eq!(selected(&mut app), Some(4));
    change_view(&mut app, |view| view.filters.text = "item 3".into());
    assert_eq!(selected(&mut app), None);
}
