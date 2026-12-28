//! The tab "Docs" of a space in Jira.

use gpui_kit::{TestAppContext, px, size, test::TestWindowExt};
use jirst_core::wiki::{Life, WikiEvent};

use super::{
    page_tests::{line, settle, text},
    screens::WikiScreen,
    side::Side,
    tests::{go, has_confluence, here, open, page, with},
    tree::Key,
    tree_tests::{HOME, TEAM, content, cursor, keys, put, says, small, space, tree, wiki},
};
use crate::{
    board::tests::{has_label, is_on_screen, press, type_text},
    screens::Screen,
    space::docs::spaces,
    testing::TestApp,
};

const OTHER: u64 = 8;

fn docs(content: Option<u64>) -> Screen {
    Screen::Docs {
        space: "1".into(),
        board: Some("10".into()),
        content: content.map(|it| it.to_string()),
    }
}

/// On the board of the space "Alpha", with these spaces in Confluence.
fn start<'a>(cx: &'a mut TestAppContext, names: [&str; 2]) -> TestApp<'a> {
    let mut app = copying(cx, names);
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    app
}

/// The same during the first copy.
fn copying<'a>(cx: &'a mut TestAppContext, names: [&str; 2]) -> TestApp<'a> {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let spaces = [
            space(TEAM, names[0], Some(HOME)),
            space(OTHER, names[1], None),
        ];
        store.put_spaces(&spaces).unwrap();
        store.put_content(&small()).unwrap();
        let mut elsewhere = content(900, 0, "Elsewhere");
        elsewhere.space = OTHER;
        store.put_content(&[elsewhere]).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    app
}

/// Takes the first of the list, which has the keyboard after a click in it.
fn choose(app: &mut TestApp, typed: &str) {
    with(app, |shell, window, cx| {
        let focus = shell.wiki_focus(cx).unwrap();
        focus.focus(window, cx);
    });
    type_text(app, typed);
    press(app, "enter");
    app.settle();
    // The place of the list is known after the first frame.
    app.window(|_, _| {});
}

fn in_tree(app: &mut TestApp) -> bool {
    let tree = tree(app);
    app.window(|window, cx| tree.read(cx).has_keyboard(window, cx))
}

fn in_page(app: &mut TestApp) -> bool {
    with(app, |shell, window, cx| {
        let page = shell.open_page();
        page.is_some_and(|it| it.read(cx).has_keyboard(window, cx))
    })
}

#[gpui_kit::test]
fn no_confluence(cx: &mut TestAppContext) {
    let mut app = open(cx);
    assert!(is_on_screen(&mut app, "tab-docs"));
    has_confluence(&mut app, false);
    assert!(!is_on_screen(&mut app, "tab-docs"));

    // It goes while someone is in it, and comes back.
    has_confluence(&mut app, true);
    app.click("tab-docs");
    assert_eq!(here(&mut app), docs(None));
    has_confluence(&mut app, false);
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    assert!(is_on_screen(&mut app, "card-AB-1"));
    has_confluence(&mut app, true);
    app.click("tab-docs");
    assert_eq!(here(&mut app), docs(None));
}

#[gpui_kit::test]
fn two_spaces_one_name(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Alpha", "alpha"]);
    wiki(&mut app, |store| {
        // It comes first by name and has a star, and still isn't on top.
        let mut first = space(9, "Aardvark", None);
        first.starred = Some(true);
        store.put_spaces(&[first]).unwrap();
    });
    let copy = with(&mut app, |shell, _, _| shell.wiki.copy.clone());
    let found = spaces(&copy, "Alpha", None, "");
    let hints: Vec<_> = found
        .all
        .iter()
        .map(|it| it.hint.clone().unwrap())
        .collect();
    assert_eq!(hints, ["K7", "K8", "K9"]);
    app.click("tab-docs");
    assert!(is_on_screen(&mut app, "choose-docs"));
    // Their keys tell them apart.
    assert!(has_label(&mut app, "alpha, K8"));
    choose(&mut app, "k8");
    let open = with(&mut app, |shell, _, _| shell.open_docs().map(|it| it.1));
    assert_eq!(open, Some(OTHER));
    assert_eq!(keys(&mut app), [Key::Content(900)]);
}

#[gpui_kit::test]
fn space_with_the_same_name_is_on_top(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Beta", "Alpha"]);
    app.click("tab-docs");
    // The other one has the star.
    choose(&mut app, "");
    press(&mut app, "down");
    press(&mut app, "enter");
    let open = with(&mut app, |shell, _, _| shell.open_docs().map(|it| it.1));
    assert_eq!(open, Some(OTHER));
}

#[gpui_kit::test]
fn back_to_the_board(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    app.click("tab-docs");
    choose(&mut app, "team");
    // The overview opens, and the tree has no blog.
    assert_eq!(here(&mut app), docs(Some(HOME)));
    assert!(!keys(&mut app).contains(&Key::Blog));
    app.click("tree-row-1");
    assert_eq!(here(&mut app), docs(Some(1)));
    assert!(is_on_screen(&mut app, "page") && is_on_screen(&mut app, "tab-docs"));
    let side = with(&mut app, |shell, _, _| shell.screens.side());
    assert_eq!(side, Side::Jira);

    app.click("tab-board");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    app.click("tab-docs");
    assert_eq!(here(&mut app), docs(Some(1)));
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), Screen::Board("10".into()));
    app.click("tab-docs");
    app.restart();
    assert_eq!(here(&mut app), docs(Some(1)));

    // A link to a page of another space goes to the side of Confluence, and "Back" comes back.
    go(&mut app, page("900"));
    assert_eq!(here(&mut app), page("900"));
    press(&mut app, "alt-left");
    assert_eq!(here(&mut app), docs(Some(1)));
}

/// What someone looks at here doesn't change the sidebar of Confluence.
#[gpui_kit::test]
fn sidebar_keeps_its_own_space(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    go(&mut app, page("900"));
    app.click("side-jira");
    app.click("tab-docs");
    choose(&mut app, "team");
    app.click("tree-row-1");
    app.click("side-confluence");
    assert_eq!(here(&mut app), page("900"));
    assert_eq!(
        super::tree_tests::read(&mut app, |it| it.space()),
        Some(OTHER)
    );
    // Also on a screen that isn't about a space.
    app.click("side-jira");
    go(&mut app, Screen::Wiki(WikiScreen::Home));
    assert_eq!(
        super::tree_tests::read(&mut app, |it| it.space()),
        Some(OTHER)
    );
    assert!(keys(&mut app).contains(&Key::Blog));
}

#[gpui_kit::test]
fn chosen_space_disappears(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    app.click("tab-docs");
    choose(&mut app, "team");
    app.click("tree-row-1");
    wiki(&mut app, |store| store.remove_spaces(&[TEAM]).unwrap());
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(here(&mut app), docs(None));
    let went = app.window(|window, _| window.find("docs-went").label().map(String::from));
    assert!(went.unwrap().starts_with("Team is gone"));
    assert!(!is_on_screen(&mut app, "content-tree"));

    // It comes back, with what was open.
    wiki(&mut app, |store| {
        store
            .put_spaces(&[space(TEAM, "Team", Some(HOME))])
            .unwrap();
        store.put_content(&small()).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(here(&mut app), docs(Some(1)));
    assert!(is_on_screen(&mut app, "tree-row-1"));
}

/// During the first copy nothing says that it is gone.
#[gpui_kit::test]
fn space_that_is_not_here_yet(cx: &mut TestAppContext) {
    let mut app = copying(cx, ["Team", "Another"]);
    app.click("tab-docs");
    choose(&mut app, "team");
    wiki(&mut app, |store| {
        store.remove_spaces(&[TEAM, OTHER]).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    let went = app.window(|window, _| window.find("docs-went").label().map(String::from));
    assert!(went.unwrap().starts_with("Team isn't here yet"));
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    app.click("tab-docs");
    choose(&mut app, "team");
    assert!(in_tree(&mut app), "it goes on in the tree");
    press(&mut app, "down");
    assert_eq!(cursor(&mut app), Some(Key::Content(1)));
    press(&mut app, "right");
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(here(&mut app), docs(Some(2)));
    assert!(in_tree(&mut app), "and stays there");
    // The keys are those of Confluence in here, and of Jira elsewhere.
    let side = |app: &mut TestApp| with(app, |shell, window, cx| shell.side_of_keys(window, cx));
    assert_eq!(side(&mut app), Side::Confluence);
    app.click("tab-board");
    assert_eq!(side(&mut app), Side::Jira);
}

#[gpui_kit::test]
fn narrow(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    app.click("tab-docs");
    choose(&mut app, "team");
    let both = |app: &mut TestApp| {
        app.settle();
        // What shows depends on how wide it was drawn.
        for _ in 0..2 {
            app.window(|window, cx| window.simulate_next_frame(cx));
        }
        (is_on_screen(app, "content-tree"), is_on_screen(app, "page"))
    };
    app.cx
        .simulate_window_resize(app.handle, size(px(1400.), px(800.)));
    assert_eq!(both(&mut app), (true, true));
    // The one with the keyboard stays.
    app.cx
        .simulate_window_resize(app.handle, size(px(720.), px(640.)));
    assert_eq!(both(&mut app), (true, false));
    assert!(in_tree(&mut app));
    press(&mut app, "down");
    press(&mut app, "enter");
    assert_eq!(both(&mut app), (false, true));
    assert_eq!(here(&mut app), docs(Some(1)));
    assert!(in_page(&mut app));
    app.click("docs-content");
    assert_eq!(both(&mut app), (true, false));
    assert!(in_tree(&mut app));
    app.click("docs-page");
    assert_eq!(both(&mut app), (false, true));
    assert!(in_page(&mut app));
}

/// The draft opens next to the tree, and when it goes, the overview is there.
#[gpui_kit::test]
fn new_page(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    wiki(&mut app, |store| {
        let mut team = space(TEAM, "Team", Some(HOME));
        team.operations = Some(vec!["create page".into()]);
        store.put_spaces(&[team]).unwrap();
    });
    put(&mut app, &small());
    app.click("tab-docs");
    choose(&mut app, "team");
    app.click("tree-row-1");
    with(&mut app, |shell, window, cx| {
        shell.create_content(super::create::What::Page, None, window, cx);
    });
    let Screen::Docs {
        content: Some(id), ..
    } = here(&mut app)
    else {
        panic!("{:?}", here(&mut app));
    };
    let id: u64 = id.parse().unwrap();
    assert!(jirst_core::edits::is_new(id));
    with(&mut app, |shell, _, cx| shell.delete_new_draft(id, cx));
    assert_eq!(here(&mut app), docs(Some(HOME)));
}

fn went(app: &mut TestApp) -> Option<String> {
    app.window(|window, _| {
        let line = window.try_find("docs-went")?;
        line.label().map(String::from)
    })
}

/// It has a row in the tree, so it opens like the others, but not by itself.
#[gpui_kit::test]
fn archived_page(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    let mut old = content(300, HOME, "Old");
    old.status = Life::Archived;
    put(&mut app, &[old]);
    app.click("tab-docs");
    choose(&mut app, "team");
    press(&mut app, "end");
    press(&mut app, "right");
    press(&mut app, "down");
    assert_eq!(cursor(&mut app), Some(Key::Content(300)));
    press(&mut app, "enter");
    assert_eq!(here(&mut app), docs(Some(300)));
    app.click("tab-board");
    app.click("tab-docs");
    assert_eq!(here(&mut app), docs(Some(HOME)));
    // As a link does.
    go(&mut app, page("300"));
    assert_eq!(here(&mut app), docs(Some(300)));
}

#[gpui_kit::test]
fn unreadable_copy(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    app.click("tab-docs");
    choose(&mut app, "team");
    says(&mut app, WikiEvent::Unreadable { loses_drafts: true });
    assert_eq!(here(&mut app), docs(None));
    assert!(is_on_screen(&mut app, "read-docs-again"));
    assert_eq!(went(&mut app), None, "nobody knows whether it is gone");
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(here(&mut app), docs(Some(HOME)));
}

/// The list was made during the first copy, and the rest came while someone was elsewhere.
#[gpui_kit::test]
fn list_is_new_each_time(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    app.click("tab-docs");
    app.click("tab-board");
    wiki(&mut app, |store| {
        store.put_spaces(&[space(9, "Later", None)]).unwrap();
    });
    says(&mut app, WikiEvent::Spaces);
    app.click("tab-docs");
    choose(&mut app, "later");
    let open = with(&mut app, |shell, _, _| shell.open_docs().map(|it| it.1));
    assert_eq!(open, Some(9));
}

/// Whoever is writing keeps the page, and hears it when they are done.
#[gpui_kit::test]
fn space_goes_while_writing(cx: &mut TestAppContext) {
    let mut app = start(cx, ["Team", "Another"]);
    wiki(&mut app, |store| {
        let text = text("Quotes", vec![line("Words")], 1);
        store.put_text(1, &text).unwrap();
    });
    app.click("tab-docs");
    choose(&mut app, "team");
    with(&mut app, |shell, window, cx| {
        shell.edit_content(1, window, cx)
    });
    settle(&mut app);
    let is_writing = |app: &mut TestApp| with(app, |shell, _, cx| shell.page_in_editor(cx));
    assert_eq!(is_writing(&mut app), Some(1));
    wiki(&mut app, |store| store.remove_spaces(&[TEAM]).unwrap());
    says(&mut app, WikiEvent::Spaces);
    assert_eq!(here(&mut app), docs(Some(1)));
    assert_eq!(is_writing(&mut app), Some(1));
    let page = with(&mut app, |shell, _, _| shell.open_page().unwrap());
    app.window(|window, cx| page.update(cx, |page, cx| page.leave_editor(window, cx)));
    settle(&mut app);
    assert_eq!(here(&mut app), docs(None));
    assert!(went(&mut app).unwrap().starts_with("Team is gone"));
}
