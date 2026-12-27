use gpui_kit::{
    FocusHandle, Focusable, MouseButton, NavigationDirection, Render, TestAppContext, point,
    test::{TestEventExt, TestWindowExt},
};
use jirst_core::{model::RefKind, sync::SyncEvent};
use serde_json::json;

use super::*;
use crate::{
    board::tests::{
        TO_DO, area, boards, cards, changed, has_label, is_on_screen, item, news, open_board,
        press, settings, start, store, type_text,
    },
    testing::TestApp,
};

/// A screen that isn't a board, which the app doesn't have yet.
pub(super) struct MadeUp {
    name: String,
    focus: Option<FocusHandle>,
}

impl MadeUp {
    pub fn new(name: &str) -> MadeUp {
        MadeUp {
            name: name.into(),
            focus: None,
        }
    }
}

impl Focusable for MadeUp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone().unwrap()
    }
}

impl Render for MadeUp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.get_or_insert_with(|| cx.focus_handle());
        div()
            .id("made-up")
            .aria_label(self.name.clone())
            .track_focus(focus)
            .size_full()
            .child(self.name.clone())
            .test_support()
    }
}

/// Only for a board that counts an estimate.
const WITH_ESTIMATE: &[Tab] = &[
    BOARD,
    Tab {
        name: "Made Up",
        shown: |board, _| board.is_some_and(|board| board.estimate.is_some()),
        screen: |board, space| Screen::MadeUp(format!("{} in {space}", board.unwrap().id)),
    },
];
/// Only when the space has turned it on.
const WITH_FEATURE: &[Tab] = &[
    BOARD,
    Tab {
        name: "Made Up",
        shown: |_, features| features.on("jsw.classic.releases"),
        screen: |_, space| Screen::MadeUp(format!("Space {space}")),
    },
];
const ENTRY: &[TopEntry] = &[TopEntry {
    name: "Alone",
    icon: IconName::House,
    screen: || Screen::MadeUp("Alone".into()),
}];

fn estimated(id: &str) -> BoardSettings {
    let mut settings = settings(id);
    settings.estimate = Some("customfield_2".into());
    settings
}

fn with<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
) -> R {
    let shell = app.shell();
    let done = app.window(|window, cx| shell.update(cx, |shell, cx| act(shell, window, cx)));
    app.settle();
    done
}

/// Has these tabs and entries, as after a block that adds them.
fn add(app: &mut TestApp, tabs: &'static [Tab], entries: &'static [TopEntry]) {
    with(app, |shell, _, _| {
        shell.screens.tabs = tabs;
        shell.screens.in_jira = entries;
    });
    app.sync_says(SyncEvent::ReferencesChanged);
}

fn here(app: &mut TestApp) -> Option<Screen> {
    with(app, |shell, _, _| {
        shell.screens.here.clone().map(|it| it.screen)
    })
}

fn on_board(id: &str) -> Option<Screen> {
    Some(Screen::Board(id.into()))
}

fn made_up(name: &str) -> Option<Screen> {
    Some(Screen::MadeUp(name.into()))
}

/// Boards 10 and 20 with 60 cards. Board 10 is open.
fn two_boards(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=60).map(|id| item(id, TO_DO, json!({}))).collect();
    let mut app = start(cx, estimated("10"), items);
    store(&mut app, |store| {
        store.save_board(&settings("20"), &[]).unwrap()
    });
    app
}

fn is_focused(app: &mut TestApp, id: &'static str) -> bool {
    app.window(|window, _| window.find(id).focused() == Some(true))
}

#[gpui_kit::test]
fn tabs_follow_the_space(cx: &mut TestAppContext) {
    let mut app = two_boards(cx);
    // With only "Board" there is no row.
    add(&mut app, &TABS[1..2], &[]);
    assert!(!is_on_screen(&mut app, "tab-row"));
    add(&mut app, WITH_ESTIMATE, &[]);
    assert!(is_on_screen(&mut app, "tab-made up"));
    app.click("tab-made up");
    // It gets the board and the space it belongs to, and the tabs of the board stay.
    assert_eq!(here(&mut app), made_up("10 in 1"));
    assert!(has_label(&mut app, "10 in 1"));
    let is_selected = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).selected() == Some(true))
    };
    assert!(is_selected(&mut app, "tab-made up") && !is_selected(&mut app, "tab-board"));
    app.click("tab-board");
    assert_eq!(here(&mut app), on_board("10"));

    open_board(&mut app, "20");
    assert!(!is_on_screen(&mut app, "tab-row"));
    store(&mut app, |store| {
        store.save_board(&estimated("20"), &[]).unwrap()
    });
    news(&mut app, SyncEvent::BoardChanged { id: "20".into() });
    assert!(is_on_screen(&mut app, "tab-row"));

    // Nobody knows yet what the space has turned on.
    add(&mut app, WITH_FEATURE, &[]);
    assert!(!is_on_screen(&mut app, "tab-row"));
}

/// By the features of the space that the board belongs to.
#[test]
fn features_decide() {
    let dir = tempfile::tempdir().unwrap();
    let key = jirst_core::store::DbKey::random().unwrap();
    let mut store = Store::open(&dir.path().join("copy.db"), &key).unwrap();
    store.save_board(&settings("10"), &[]).unwrap();
    let mut names = |on: &[&str], space| {
        store.set_features("1", on).unwrap();
        let tabs = shown(&store, WITH_FEATURE, Some("10"), space).unwrap();
        tabs.into_iter().map(|(name, _)| name).collect::<Vec<_>>()
    };
    let on: &[&str] = &["jsw.classic.releases"];
    assert_eq!(names(on, Some("1")), ["Board", "Made Up"]);
    assert_eq!(names(on, Some("2")), [""; 0]);
    assert_eq!(names(on, None), [""; 0]);
    assert_eq!(names(&["jsw.classic.reports"], Some("1")), [""; 0]);
}

#[gpui_kit::test]
fn tabs_by_keyboard(cx: &mut TestAppContext) {
    let mut app = two_boards(cx);
    add(&mut app, WITH_ESTIMATE, ENTRY);
    for _ in 0..9 {
        if !is_focused(&mut app, "tab-board") {
            press(&mut app, "tab");
        }
    }
    // The arrows go along the tabs, and not along the cards.
    press(&mut app, "right");
    assert!(is_focused(&mut app, "tab-made up"));
    let area = area(&mut app);
    assert_eq!(app.cx.read(|cx| area.read(cx).current()), None);
    assert_eq!(here(&mut app), on_board("10"));
    press(&mut app, "enter");
    assert_eq!(here(&mut app), made_up("10 in 1"));
    assert!(is_focused(&mut app, "tab-made up"));
    press(&mut app, "left");
    assert!(is_focused(&mut app, "tab-board"));
    // They are one tab stop.
    press(&mut app, "tab");
    assert!(!is_focused(&mut app, "tab-board") && !is_focused(&mut app, "tab-made up"));

    let mut go = |label: &str| {
        press(&mut app, "secondary-k");
        type_text(&mut app, label);
        press(&mut app, "enter");
        here(&mut app)
    };
    assert_eq!(go("go to board"), on_board("10"));
    assert_eq!(go("go to made up"), made_up("10 in 1"));
    assert_eq!(go("go to alone"), made_up("Alone"));
}

#[gpui_kit::test]
fn entries_of_the_sidebar(cx: &mut TestAppContext) {
    let mut app = two_boards(cx);
    add(&mut app, WITH_ESTIMATE, ENTRY);
    app.click("entry-Alone");
    assert_eq!(here(&mut app), made_up("Alone"));
    // It has no board, so no tabs either, and its own name above it.
    assert!(!is_on_screen(&mut app, "tab-row"));
    let title = app.window(|window, _| window.find("board-title").label().map(String::from));
    assert_eq!(title.as_deref(), Some("Alone"));
    let is_open = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).selected() == Some(true))
    };
    assert!(is_open(&mut app, "row-entry-Alone"));
    // With the keys too, and a star does nothing there.
    press(&mut app, "s");
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), on_board("10"));
    press(&mut app, "home");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), made_up("Alone"));
    app.restart();
    // This Jirst has no such entry, but it does know the screen.
    assert_eq!(here(&mut app), made_up("Alone"));
}

#[gpui_kit::test]
fn back_and_forward(cx: &mut TestAppContext) {
    let mut app = two_boards(cx);
    add(&mut app, WITH_ESTIMATE, &[]);
    let top = |app: &mut TestApp| {
        app.window(|window, _| {
            let card = window.try_find("card-AB-20")?.bounds().top();
            // Next to the panel the bar above the board can take another row.
            Some(card - window.find("board").bounds().top())
        })
    };
    // Somewhere down the board, with a card selected and nothing in the panel.
    let to = area(&mut app);
    to.update(app.cx, |area, cx| area.show_item(20, cx));
    app.settle();
    for _ in 0..5 {
        app.window(|_, _| {});
    }
    let was = top(&mut app);
    assert!(was.is_some());

    open_board(&mut app, "20");
    assert_eq!(top(&mut app), None);
    app.click("card-AB-1");
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), on_board("10"));
    // The panel was about a card of the other board.
    assert!(!is_on_screen(&mut app, "panel"));
    assert_eq!(top(&mut app), was);
    let selected = |app: &mut TestApp| {
        let area = area(app);
        app.cx.read(|cx| area.read(cx).current())
    };
    assert_eq!(selected(&mut app), Some(20));
    press(&mut app, "alt-right");
    assert_eq!(here(&mut app), on_board("20"));
    assert_eq!(selected(&mut app), Some(1));

    // The side buttons of a mouse.
    let side = |app: &mut TestApp, direction| {
        app.window(|window, cx| {
            let at = point(px(700.), px(400.));
            window.pointer_down(at, MouseButton::Navigate(direction), cx);
            window.pointer_up(at, MouseButton::Navigate(direction), cx);
        });
        app.settle();
    };
    side(&mut app, NavigationDirection::Back);
    assert_eq!(here(&mut app), on_board("10"));
    side(&mut app, NavigationDirection::Back);
    assert_eq!(here(&mut app), on_board("10"));
    side(&mut app, NavigationDirection::Forward);
    assert_eq!(here(&mut app), on_board("20"));

    // Another way from there forgets what was ahead.
    press(&mut app, "alt-left");
    app.click("tab-made up");
    press(&mut app, "alt-right");
    assert_eq!(here(&mut app), made_up("10 in 1"));
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), on_board("10"));

    // Between the tabs of a board the panel stays, and "Back" goes back in there first.
    with(&mut app, |shell, window, cx| {
        shell.open_item(1, window, cx);
        shell.panel.update(cx, |panel, cx| panel.go_to(2, cx));
    });
    app.click("tab-made up");
    assert!(is_on_screen(&mut app, "panel"));
    press(&mut app, "alt-left");
    let open = with(&mut app, |shell, _, cx| shell.panel.read(cx).item());
    assert_eq!((open, here(&mut app)), (Some(1), made_up("10 in 1")));
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), on_board("10"));
}

#[gpui_kit::test]
fn changes_show_when_a_board_opens_again(cx: &mut TestAppContext) {
    let mut app = two_boards(cx);
    open_board(&mut app, "20");
    store(&mut app, |store| store.remove_work_items(&[1]).unwrap());
    news(&mut app, changed(&[1]));
    press(&mut app, "alt-left");
    assert_eq!(cards(&mut app)[TO_DO][0], 2);
}

#[gpui_kit::test]
fn back_skips_what_is_gone(cx: &mut TestAppContext) {
    let mut app = two_boards(cx);
    add(&mut app, WITH_ESTIMATE, ENTRY);
    open_board(&mut app, "20");
    app.click("entry-Alone");
    store(&mut app, |store| {
        let left: Vec<_> = boards().into_iter().filter(|it| it.id != "20").collect();
        let left: Vec<_> = left
            .into_iter()
            .filter(|it| it.kind == RefKind::Board)
            .collect();
        store.replace_references(RefKind::Board, &left).unwrap();
    });
    app.sync_says(SyncEvent::ReferencesChanged);
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), on_board("10"));
}

#[gpui_kit::test]
fn opens_where_you_left(cx: &mut TestAppContext) {
    let mut app = two_boards(cx);
    add(&mut app, WITH_ESTIMATE, &[]);
    app.click("tab-made up");
    app.quit();
    app.start_without_settling();
    // In the first frame already.
    assert!(app.window(|window, _| window.try_find("made-up").is_some()));
    assert_eq!(here(&mut app), made_up("10 in 1"));

    open_board(&mut app, "20");
    app.restart();
    assert_eq!(here(&mut app), on_board("20"));
    let without = |app: &mut TestApp, setting: &str| {
        store(app, |store| {
            store.set_setting(LAST, setting).unwrap();
        });
        app.restart();
        here(app)
    };
    // A board that is gone, with and without other screens, and a screen of a newer Jirst.
    let gone = r#"{"screen":{"Board":"99"},"board":"99"}"#;
    assert_eq!(without(&mut app, gone), Some(Screen::AllWork));
    let gone = r#"{"screen":{"MadeUp":"99 in 1"},"board":"99"}"#;
    assert_eq!(without(&mut app, gone), Some(Screen::AllWork));
    let newer = r#"{"screen":{"Moon":{}},"board":"10"}"#;
    assert_eq!(without(&mut app, newer), on_board("20"));
}

#[gpui_kit::test]
fn keeps_ten_views(cx: &mut TestAppContext) {
    let mut app = two_boards(cx);
    let view =
        |app: &mut TestApp| with(app, |shell, _, _| shell.screens.view().unwrap().entity_id());
    let go = |app: &mut TestApp, name: String| {
        with(app, |shell, window, cx| {
            shell.go(Screen::MadeUp(name), window, cx)
        });
    };
    go(&mut app, "0".into());
    let first = view(&mut app);
    for at in 1..10 {
        go(&mut app, at.to_string());
    }
    go(&mut app, "0".into());
    assert_eq!(view(&mut app), first);
    // Now 1 is the oldest.
    go(&mut app, "1".into());
    let second = view(&mut app);
    for at in 10..20 {
        go(&mut app, at.to_string());
    }
    go(&mut app, "1".into());
    assert_ne!(view(&mut app), second);
}
