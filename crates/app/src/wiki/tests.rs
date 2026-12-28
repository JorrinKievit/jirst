use gpui_kit::test::{TestQueryExt, TestWindowExt};
use gpui_kit::{Context, TestAppContext, VisualTestContext, Window, px, size};
use jirst_core::sync::SyncEvent;

use super::{
    screens::WikiScreen,
    side::{NOT_HERE, Side},
};
use crate::{
    board::tests::{
        TO_DO, has_label, is_on_screen, item, open_board, press, settings, start, store, type_text,
    },
    create::tests::{know, may_create, story},
    edit::tests::edits,
    screens::Screen,
    shell::Shell,
    testing::TestApp,
};

const KEY: &str = "secondary-alt-j";

pub(super) fn page(id: &str) -> Screen {
    Screen::Wiki(WikiScreen::Content {
        id: id.into(),
        comment: None,
        version: None,
    })
}

pub(super) fn with<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
) -> R {
    let shell = app.shell();
    let done = app.window(|window, cx| shell.update(cx, |shell, cx| act(shell, window, cx)));
    app.settle();
    done
}

pub(super) fn go(app: &mut TestApp, to: Screen) {
    with(app, |shell, window, cx| shell.go(to, window, cx));
}

pub(super) fn here(app: &mut TestApp) -> Screen {
    with(app, |shell, _, _| {
        shell.screens.here.clone().unwrap().screen
    })
}

pub(super) fn has_confluence(app: &mut TestApp, has: bool) {
    store(app, |store| {
        store
            .set_setting("site.confluence", &has.to_string())
            .unwrap()
    });
    app.sync_says(SyncEvent::ReferencesChanged);
}

/// Board 10 with 60 cards, on a site with a Confluence.
pub(super) fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let items = (1..=60).map(|id| item(id, TO_DO, serde_json::json!({})));
    let mut app = start(cx, settings("10"), items.collect());
    has_confluence(&mut app, true);
    app
}

/// Where the card is on the screen, which one is selected, and whether the board has the keyboard.
fn place(app: &mut TestApp, card: &'static str) -> (gpui_kit::Pixels, Option<u64>, bool) {
    // The scrolling settles while it draws.
    for _ in 0..5 {
        app.window(|_, _| {});
    }
    with(app, |shell, window, cx| {
        let area = shell.board_area().read(cx);
        let top = window.find(card).bounds().top();
        (top, area.current(), area.focus.contains_focused(window, cx))
    })
}

#[gpui_kit::test]
fn switch_keeps_the_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with(&mut app, |shell, window, cx| {
        let area = shell.board_area().clone();
        area.update(cx, |area, cx| area.show_item(30, cx));
        area.read(cx).focus.clone().focus(window, cx);
    });
    let was = place(&mut app, "card-AB-30");
    assert_eq!((was.1, was.2), (Some(30), true));
    press(&mut app, KEY);
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Home));
    go(&mut app, page("7"));
    press(&mut app, KEY);
    assert_eq!(place(&mut app, "card-AB-30"), was);
    // The keys go on from that card.
    press(&mut app, "down");
    assert_eq!(place(&mut app, "card-AB-30").1, Some(31));

    // The other side has its own place, and the mouse gets there too.
    app.click("side-confluence");
    assert_eq!(here(&mut app), page("7"));
    app.click("side-jira");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    let (_, card, has_keyboard) = place(&mut app, "card-AB-31");
    assert_eq!((card, has_keyboard), (Some(31), true));
}

/// Someone who goes with the keyboard on the switch stays on it.
#[gpui_kit::test]
fn switch_by_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let is_on = |app: &mut TestApp, id: &'static str| {
        app.window(|window, _| window.find(id).focused() == Some(true))
    };
    app.window(|window, cx| window.blur(cx));
    app.settle();
    press(&mut app, "tab");
    assert!(is_on(&mut app, "side-jira"));
    press(&mut app, "right");
    assert!(is_on(&mut app, "side-confluence"));
    press(&mut app, "enter");
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Home));
    assert!(is_on(&mut app, "side-confluence"));
    press(&mut app, "left");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    assert!(is_on(&mut app, "side-jira"));
}

#[gpui_kit::test]
fn back_crosses_the_sides(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with(&mut app, |shell, window, cx| {
        shell.open_item(3, window, cx);
        shell.panel.read(cx).focus.clone().focus(window, cx);
    });
    // As a link in its description does.
    go(&mut app, page("7"));
    assert!(!is_on_screen(&mut app, "panel"));
    go(&mut app, page("8"));
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), page("7"));
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    let (open, has_keyboard) = with(&mut app, |shell, window, cx| {
        let panel = shell.panel.read(cx);
        (panel.item(), panel.focus.contains_focused(window, cx))
    });
    assert_eq!((open, has_keyboard), (Some(3), true));
    press(&mut app, "alt-right");
    assert_eq!(here(&mut app), page("7"));
    assert!(!is_on_screen(&mut app, "panel"));

    // Another screen of Jira isn't where that work item was.
    go(&mut app, Screen::AllWork);
    assert!(!is_on_screen(&mut app, "panel"));
}

#[gpui_kit::test]
fn opens_on_the_last_side(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("side-confluence");
    app.click("entry-Recent");
    app.restart();
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Recent));
    assert!(is_on_screen(&mut app, "row-entry-Drafts"));
    assert!(!is_on_screen(&mut app, "row-entry-All work"));
    // The other side was remembered too.
    press(&mut app, KEY);
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    app.restart();
    press(&mut app, KEY);
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Recent));
}

/// The names of the actions in the palette for this text.
fn found(app: &mut TestApp, text: &str) -> bool {
    press(app, "secondary-k");
    type_text(app, text);
    let found = has_label(app, text);
    while is_on_screen(app, "palette") {
        press(app, "escape");
    }
    found
}

#[gpui_kit::test]
fn no_confluence(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert!(found(&mut app, "Switch to Confluence"));
    assert!(found(&mut app, "Go to Drafts in Confluence"));
    app.click("side-confluence");
    assert!(found(&mut app, "Switch to Jira"));

    // It goes while someone is in it. The work item beside the board is there again.
    app.click("side-jira");
    with(&mut app, |shell, window, cx| shell.open_item(3, window, cx));
    app.click("side-confluence");
    let is_in_jira = |app: &mut TestApp| {
        assert_eq!(here(app), Screen::Board("10".into()));
        assert!(!is_on_screen(app, "side-switch"));
        assert!(is_on_screen(app, "row-entry-All work"));
        assert!(!found(app, "Switch to Confluence"));
        assert!(!found(app, "Go to Drafts in Confluence"));
    };
    has_confluence(&mut app, false);
    is_in_jira(&mut app);
    let open = with(&mut app, |shell, _, cx| shell.panel.read(cx).item());
    assert_eq!(open, Some(3));
    let text = format!("{NOT_HERE} any more, so this is Jira.");
    assert!(has_label(&mut app, &text));
    press(&mut app, KEY);
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert_eq!(said, NOT_HERE);
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), Screen::Board("10".into()));

    has_confluence(&mut app, true);
    app.click("side-confluence");
    // Not knowing isn't the same as gone.
    let is_gone = |app: &mut TestApp, confluence| {
        with(app, |shell, _, _| {
            shell.confluence = confluence;
            shell.first_spot().1
        })
    };
    assert!(!is_gone(&mut app, None) && is_gone(&mut app, Some(false)));
    is_gone(&mut app, Some(true));

    // It is gone at the next start.
    store(&mut app, |store| {
        store.set_setting("site.confluence", "false").unwrap()
    });
    app.restart();
    is_in_jira(&mut app);
    assert!(has_label(&mut app, &text));
    app.restart();
    assert!(!has_label(&mut app, &text), "only once");
}

/// Sync says it while someone types, and the rest of the sentence isn't a shortcut of the board.
#[gpui_kit::test]
fn no_confluence_while_typing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    store(&mut app, |store| {
        store.set_setting("me.id", "70121:sam").unwrap();
        know(store, "1", story(), &may_create());
    });
    let select = |app: &mut TestApp| {
        with(app, |shell, window, cx| {
            let area = shell.board_area().clone();
            area.update(cx, |area, cx| area.show_item(3, cx));
            area.read(cx).focus.clone().focus(window, cx);
        });
    };
    select(&mut app);
    app.click("side-confluence");
    with(&mut app, |shell, window, cx| shell.create_here(window, cx));
    type_text(&mut app, "a");
    has_confluence(&mut app, false);
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    press(&mut app, "i");
    let form = with(&mut app, |shell, _, _| shell.creating.clone().unwrap());
    assert_eq!(app.cx.read(|cx| form.read(cx).summary(cx)), "ai");
    assert!(edits(&mut app).is_empty());
    press(&mut app, "escape");
    app.wait(std::time::Duration::from_secs(1));

    // The same for a comment. Its work item stays, and not the one that was beside the board.
    has_confluence(&mut app, true);
    select(&mut app);
    with(&mut app, |shell, window, cx| shell.open_item(4, window, cx));
    app.click("side-confluence");
    with(&mut app, |shell, window, cx| shell.open_item(5, window, cx));
    let panel = with(&mut app, |shell, _, _| shell.panel.clone());
    app.window(|window, cx| panel.update(cx, |panel, cx| panel.write_comment(window, cx)));
    app.settle();
    app.window(|_, _| {});
    type_text(&mut app, "a");
    has_confluence(&mut app, false);
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    press(&mut app, "i");
    let (item, written) = app.cx.read(|cx| {
        let panel = panel.read(cx);
        (panel.item(), panel.written(None, cx))
    });
    assert_eq!((item, written.as_deref()), (Some(5), Some("ai")));
    assert!(edits(&mut app).is_empty());
}

#[gpui_kit::test]
fn one_letter_two_meanings(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let makes = |app: &mut TestApp| with(app, |shell, _, _| shell.creating.is_some());
    app.click("side-confluence");
    press(&mut app, "c");
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert!(said.starts_with("Open a space first"), "{said}");
    assert!(!makes(&mut app));
    // Its keys show first, and those of Jira say so.
    press(&mut app, "?");
    let top = |app: &mut TestApp, label: &str| {
        app.window(|window, _| window.find_by_label(label).bounds().top())
    };
    let ours = top(&mut app, "Create a page: C");
    assert!(ours < top(&mut app, "Create work item: C"));
    press(&mut app, "escape");
    app.wait(std::time::Duration::from_secs(1));

    app.click("side-jira");
    app.cx
        .update(|cx| cx.open_url("https://example.com/before"));
    press(&mut app, "c");
    assert!(makes(&mut app));
    let url = app.cx.opened_url();
    assert_eq!(url.as_deref(), Some("https://example.com/before"));
}

/// A work item on the side of Confluence has the keys of Jira, while the keyboard is in it.
#[gpui_kit::test]
fn keys_of_a_work_item(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("side-confluence");
    let mut side = |in_panel: bool| {
        with(&mut app, |shell, window, cx| {
            shell.open_item(3, window, cx);
            let panel = shell.panel.read(cx).focus.clone();
            let focus = if in_panel {
                panel
            } else {
                shell.view_focus.clone()
            };
            focus.focus(window, cx);
            shell.side_of_keys(window, cx)
        })
    };
    assert_eq!(side(false), Side::Confluence);
    assert_eq!(side(true), Side::Jira);
    app.cx
        .update(|cx| cx.open_url("https://example.com/before"));
    press(&mut app, "c");
    assert!(with(&mut app, |shell, _, _| shell.creating.is_some()));
    let url = app.cx.opened_url();
    assert_eq!(url.as_deref(), Some("https://example.com/before"));
}

#[gpui_kit::test]
fn notifications_are_on_both(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("side-confluence");
    go(&mut app, Screen::Notifications);
    let side = |app: &mut TestApp| with(app, |shell, _, _| shell.screens.side());
    assert_eq!(side(&mut app), Side::Confluence);
    press(&mut app, KEY);
    assert_eq!(side(&mut app), Side::Jira);
    go(&mut app, Screen::Notifications);
    assert_eq!(side(&mut app), Side::Jira);
}

/// Each side has its own order, although some names are on both.
#[gpui_kit::test]
fn sidebars_apart(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("side-confluence");
    with(&mut app, |shell, window, cx| {
        shell.customize_sidebar(window, cx)
    });
    app.wait(std::time::Duration::from_secs(1));
    app.click("show-Recent");
    press(&mut app, "escape");
    app.wait(std::time::Duration::from_secs(1));
    assert!(!is_on_screen(&mut app, "row-entry-Recent"));
    assert!(is_on_screen(&mut app, "row-entry-Starred"));
    app.click("side-jira");
    assert!(
        has_label(&mut app, "Alpha board"),
        "in its own Recent and Spaces"
    );
    let parts = with(&mut app, |shell, _, _| shell.parts());
    assert!(parts.iter().all(|(_, is_shown)| *is_shown));
}

#[gpui_kit::test]
fn not_built_yet(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, page("7"));
    app.click("page-in-browser");
    let expected = "https://example.atlassian.net/wiki/pages/viewpage.action?pageId=7";
    assert_eq!(app.cx.opened_url().as_deref(), Some(expected));
    // A link to a space that can't be one. It has no address of its own, and the link doesn't
    // promise one.
    let space = "HR".into();
    go(&mut app, Screen::Wiki(WikiScreen::Manage { space }));
    assert!(has_label(&mut app, "Open Confluence"));
    app.click("open-wiki");
    let expected = "https://example.atlassian.net/wiki/home";
    assert_eq!(app.cx.opened_url().as_deref(), Some(expected));
    // Jira's button would make a work item.
    assert!(!is_on_screen(&mut app, "create"));
    open_board(&mut app, "10");
    assert!(is_on_screen(&mut app, "create"));
}

#[gpui_kit::test]
fn narrow(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.cx
        .simulate_window_resize(app.handle, size(px(720.), px(640.)));
    app.settle();
    app.window(|window, _| {
        let row = window.find("side-switch").bounds();
        let (jira, confluence) = (window.find("side-jira"), window.find("side-confluence"));
        assert!(row.left() <= jira.bounds().left());
        assert!(jira.bounds().right() <= confluence.bounds().left());
        assert!(confluence.bounds().right() <= row.right());
        assert_eq!(
            (jira.label(), confluence.label()),
            (Some("Jira"), Some("Confluence"))
        );
    });
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("side-confluence");
    let tree = app.window(|window, _| {
        let confluence = window.find("side-confluence");
        let jira = window.find("side-jira");
        assert_eq!(
            (jira.selected(), confluence.selected()),
            (Some(false), Some(true))
        );
        assert_eq!(confluence.role(), Some(gpui_kit::Role::Tab));
        confluence.label().map(String::from)
    });
    assert_eq!(tree.as_deref(), Some("Confluence"));
    // And its place among the two, which only the tree for a screen reader has.
    VisualTestContext::from_window(app.handle, app.cx).simulate_accessibility_activation();
    app.window(|window, _| window.refresh());
    let tree = app.window(|window, _| window.debug_a11y_tree_json().expect("a tree"));
    // Counted from zero there.
    let confluence = tree.split(r#""label": "Confluence""#).nth(1).unwrap();
    let confluence = confluence.split('}').next().unwrap();
    assert!(
        confluence.contains(r#""position_in_set": 1"#),
        "{confluence}"
    );
    let both = tree
        .split(r#""label": "Jira or Confluence""#)
        .nth(1)
        .unwrap();
    let both = both.split('}').next().unwrap();
    assert!(both.contains(r#""size_of_set": 2"#), "{both}");
}

/// Also from a text field, and what was typed in the work item is there again.
#[gpui_kit::test]
fn switch_while_typing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let written = |app: &mut TestApp| {
        app.window(|_, _| {});
        with(app, |shell, _, cx| shell.panel.read(cx).written(None, cx))
    };
    store(&mut app, |store| {
        store.set_setting("me.id", "70121:sam").unwrap()
    });
    with(&mut app, |shell, window, cx| shell.open_item(3, window, cx));
    let panel = with(&mut app, |shell, _, _| shell.panel.clone());
    app.window(|window, cx| panel.update(cx, |panel, cx| panel.write_comment(window, cx)));
    app.settle();
    app.window(|_, _| {});
    type_text(&mut app, "Half a sentence");
    assert_eq!(written(&mut app).as_deref(), Some("Half a sentence"));
    press(&mut app, KEY);
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Home));
    press(&mut app, KEY);
    assert_eq!(written(&mut app).as_deref(), Some("Half a sentence"));
}

/// Sync can remove the work item while someone is on the other side.
#[gpui_kit::test]
fn work_item_went(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with(&mut app, |shell, window, cx| {
        shell.open_item(3, window, cx);
        shell.panel.read(cx).focus.clone().focus(window, cx);
    });
    press(&mut app, KEY);
    store(&mut app, |store| store.remove_work_items(&[3]).unwrap());
    app.sync_says(SyncEvent::ReferencesChanged);
    press(&mut app, KEY);
    assert!(!is_on_screen(&mut app, "panel"));
    // The keyboard is somewhere that works.
    press(&mut app, KEY);
    assert_eq!(here(&mut app), Screen::Wiki(WikiScreen::Home));
}

/// However many pages someone reads, the other side stays as it was.
#[gpui_kit::test]
fn many_pages(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, Screen::AllWork);
    let view =
        |app: &mut TestApp| with(app, |shell, _, _| shell.screens.view().unwrap().entity_id());
    let was = view(&mut app);
    for id in 0..15 {
        go(&mut app, page(&id.to_string()));
    }
    press(&mut app, KEY);
    assert_eq!(here(&mut app), Screen::AllWork);
    assert_eq!(view(&mut app), was);
}

/// The keys that Confluence has for its screens.
#[gpui_kit::test]
fn keys_to_screens(cx: &mut TestAppContext) {
    let mut app = open(cx);
    app.click("side-confluence");
    for (key, screen) in [
        ("secondary-alt-g", Screen::Wiki(WikiScreen::Recent)),
        ("secondary-alt-8", Screen::Wiki(WikiScreen::Starred)),
        ("secondary-alt-h", Screen::Wiki(WikiScreen::Home)),
        ("secondary-alt-o", Screen::Notifications),
    ] {
        press(&mut app, key);
        assert_eq!(here(&mut app), screen, "{key}");
    }
    // Those have the keys of Jira, on both sides.
    go(&mut app, Screen::Wiki(WikiScreen::Home));
    for (key, why) in [
        ("ctrl-alt-f", "Open a page first"),
        ("ctrl-shift-i", "Open a page first"),
        ("secondary-alt-v", "Open a space first"),
        ("f7", "Open a page first"),
        ("ctrl-]", "Open a page first"),
        ("ctrl-.", "Open a page first"),
        ("secondary-shift-u", "Open a page first"),
        ("t", "Open a page first"),
        ("w", "Open a page first"),
    ] {
        with(&mut app, |shell, _, cx| shell.say("Before".into(), cx));
        press(&mut app, key);
        let said = with(&mut app, |shell, _, _| shell.last_said());
        assert_eq!(said, why, "{key}");
    }
    // In Jira they do nothing.
    app.click("side-jira");
    let before = here(&mut app);
    press(&mut app, "secondary-alt-g");
    assert_eq!(here(&mut app), before);
}

/// On a German keyboard Ctrl+Alt+8 types a `[`, and that is for the sidebar.
#[cfg(target_os = "windows")]
#[gpui_kit::test]
fn bracket_on_a_german_keyboard(cx: &mut TestAppContext) {
    use gpui_kit::{KeyDownEvent, Keystroke, PlatformInput};
    let mut app = open(cx);
    app.click("side-confluence");
    let before = here(&mut app);
    app.window(|window, cx| {
        let event = KeyDownEvent {
            keystroke: Keystroke {
                key_char: Some("[".into()),
                ..Keystroke::parse("ctrl-alt-8").unwrap()
            },
            is_held: false,
            prefer_character_input: false,
        };
        window.dispatch_event(PlatformInput::KeyDown(event), cx);
    });
    assert_eq!(here(&mut app), before);
    let is_hidden = with(&mut app, |shell, _, _| shell.is_sidebar_hidden);
    assert!(is_hidden);
}
