//! Making something new, and drafts that are only here. What goes to Confluence is tested in the
//! core.

use std::time::Duration;

use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, test::TestWindowExt};
use jirst_core::{
    edits::is_new,
    wiki::{
        Content, Kind, Life, WikiEvent,
        edits::{MakeAs, Why, WikiState},
    },
};

use super::{
    links::How,
    page_tests::{
        SITE, click_id, content, follow, go, line, main, on_page, open as open_site, says, settle,
        side, text, wiki, with,
    },
    screens::WikiScreen,
    space,
};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
};

/// The site of the pages, with everything copied.
fn open(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = open_site(cx);
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap();
    });
    app
}

/// Work in the background goes over another thread and a file.
fn stored(app: &mut TestApp) {
    app.wait(Duration::from_millis(1100));
    settle(app);
}

/// Presses "Create" and chooses this.
pub(super) fn create(app: &mut TestApp, what: &str) -> u64 {
    click_id(app, "create-content");
    click_in_menu(app, what);
    settle(app);
    let id = main(app).unwrap();
    assert!(is_new(id));
    id
}

fn row(app: &mut TestApp, id: u64) -> Option<Content> {
    wiki(app, |store| store.content(id).unwrap())
}

fn all_drafts(app: &mut TestApp) -> Vec<u64> {
    wiki(app, |store| {
        let all = store.drafts().unwrap().into_iter();
        all.map(|it| it.content).collect()
    })
}

fn steps(app: &mut TestApp) -> Vec<String> {
    wiki(app, |store| {
        let all = store.edits().unwrap().into_iter();
        all.map(|it| it.step).collect()
    })
}

fn is_editing(app: &mut TestApp) -> bool {
    on_page(app, |page, _| page.editor.is_some())
}

fn label(app: &mut TestApp, id: &'static str) -> String {
    app.window(|window, _| window.find(id).label().unwrap().to_string())
}

fn point_at(app: &mut TestApp, id: String) {
    let id = gpui_kit::SharedString::from(id);
    let at = app.window(|window, _| window.find(id).bounds().center());
    let mut window = VisualTestContext::from_window(app.handle, app.cx);
    window.simulate_mouse_move(at, None, Modifiers::default());
}

fn drafts_list(app: &mut TestApp) {
    with(app, |shell, window, cx| {
        shell.go(Screen::Wiki(WikiScreen::Drafts), window, cx);
    });
    stored(app);
}

#[gpui_kit::test]
fn starts_below_the_open_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Page");
    assert!(is_editing(&mut app));
    // The cursor is in the title, and Enter goes on with the text.
    type_text(&mut app, "Roof");
    press(&mut app, "enter");
    type_text(&mut app, "words");
    stored(&mut app);
    let it = row(&mut app, id).unwrap();
    assert_eq!((&*it.title, it.parent), ("Roof", Some(2)));
    assert_eq!(
        (it.status, it.kind, it.live),
        (Life::Draft, Kind::Page, false)
    );
    // The tree has it under that name.
    assert!(is_on_screen(&mut app, format!("tree-row-{id}")));
    assert!(steps(&mut app).is_empty(), "nothing goes out by itself");

    // Publishing asks where, and Enter is enough.
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(label(&mut app, "goes-to").contains("People, Below Long page"));
    type_text(&mut app, "first");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_editing(&mut app));
    assert_eq!(steps(&mut app), ["create", "publish"]);
    assert!(all_drafts(&mut app).is_empty());
    let title = on_page(&mut app, |page, _| page.shown_title().unwrap());
    assert_eq!(title, "Roof");
}

#[gpui_kit::test]
fn empty_draft_disappears(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Page");
    go(&mut app, 3);
    settle(&mut app);
    assert!(row(&mut app, id).is_none());
    assert_eq!(main(&mut app), Some(3));
    // "Back" doesn't go to it.
    with(&mut app, |shell, window, cx| shell.back(window, cx));
    assert_eq!(main(&mut app), Some(2));

    // "Close" takes it away too, and then the page before it is there.
    let id = create(&mut app, "Blog post");
    click_id(&mut app, "close-editor");
    assert!(row(&mut app, id).is_none());
    assert_eq!(main(&mut app), Some(2));

    // Not when someone only looks at something else beside it, or goes to Jira for a moment.
    let id = create(&mut app, "Page");
    let long = format!("{SITE}/wiki/pages/viewpage.action?pageId=2");
    follow(&mut app, &long, How::Side);
    assert_eq!(side(&mut app), Some(2));
    app.click("side-jira");
    settle(&mut app);
    assert!(row(&mut app, id).is_some());
    app.click("side-confluence");
    settle(&mut app);
    assert_eq!(main(&mut app), Some(id));
    assert!(is_editing(&mut app));

    // One with something in it stays, also what was typed a moment ago.
    type_text(&mut app, "R");
    go(&mut app, 3);
    settle(&mut app);
    assert_eq!(row(&mut app, id).unwrap().title, "R");
    let in_tree = label_of(&mut app, format!("tree-row-{id}"));
    assert!(in_tree.starts_with("R,"), "{in_tree}");
    // And it opens where someone can go on.
    go(&mut app, 2);
    with(&mut app, |shell, window, cx| {
        shell.edit_content(id, window, cx)
    });
    assert!(is_editing(&mut app));
}

#[gpui_kit::test]
fn title_taken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    create(&mut app, "Page");
    type_text(&mut app, "links");
    stored(&mut app);
    assert!(is_on_screen(&mut app, "title-problem"), "before publishing");
    // The dialog says it, and nothing goes.
    press(&mut app, "secondary-enter");
    settle(&mut app);
    click_id(&mut app, "publish-now");
    assert!(steps(&mut app).is_empty());
    // A blog post can have the title of a page.
    click_id(&mut app, "as-blog-post");
    click_id(&mut app, "publish-now");
    settle(&mut app);
    assert_eq!(steps(&mut app), ["create", "publish"]);
    let id = main(&mut app).unwrap();
    assert_eq!(row(&mut app, id).unwrap().kind, Kind::Blog);

    // A page that Confluence has gets the same answer after another title.
    go(&mut app, 4);
    press(&mut app, "e");
    settle(&mut app);
    click_label(&mut app, "Title");
    press(&mut app, "secondary-a");
    type_text(&mut app, "LINKS");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(is_editing(&mut app));
    assert!(is_on_screen(&mut app, "title-problem"));
    press(&mut app, "secondary-a");
    type_text(&mut app, "Below it");
    stored(&mut app);
    assert!(
        !is_on_screen(&mut app, "title-problem"),
        "its own title is free"
    );
}

/// Who may see a new page is chosen before it goes, and waits in front of it.
#[gpui_kit::test]
fn restricted_from_the_start(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Page");
    type_text(&mut app, "Roof");
    stored(&mut app);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    let everyone = "Everyone who can see the page above it can see it.";
    assert_eq!(label(&mut app, "seen-by"), everyone);
    click_id(&mut app, "change-seen-by");
    settle(&mut app);
    click_id(&mut app, "nothing");
    click_id(&mut app, "save-restrictions");
    stored(&mut app);
    // Back in the questions, which know it.
    assert!(!is_on_screen(&mut app, "restrictions"));
    assert_eq!(label(&mut app, "seen-by"), "Only you can see it.");
    assert_eq!(steps(&mut app), ["restrict"]);
    click_id(&mut app, "publish-now");
    settle(&mut app);
    assert_eq!(steps(&mut app), ["restrict", "create", "publish"]);
    let limits = row(&mut app, id).unwrap().limits.unwrap();
    assert_eq!(limits.view.people.len(), 1);
}

/// What limits it is what is above it where it goes.
#[gpui_kit::test]
fn limited_by_its_new_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let mut above = store.content(2).unwrap().unwrap();
        let mut limits = jirst_core::wiki::Limits::default();
        limits.view.people = vec!["kim".into()];
        above.limits = Some(limits);
        store.put_content(&[above]).unwrap();
    });
    go(&mut app, 2);
    create(&mut app, "Page");
    type_text(&mut app, "Roof");
    stored(&mut app);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(label(&mut app, "seen-by").starts_with("Only people who can see “"));
    // A blog post is below nothing.
    click_id(&mut app, "as-blog-post");
    settle(&mut app);
    assert!(label(&mut app, "seen-by").starts_with("Everyone who can see the space"));
    click_id(&mut app, "change-seen-by");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "limited-by"));
}

#[gpui_kit::test]
fn parent_in_the_trash(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 4);
    let id = create(&mut app, "Page");
    type_text(&mut app, "Roof");
    stored(&mut app);
    assert!(!is_on_screen(&mut app, "place-lost"));
    wiki(&mut app, |store| {
        let gone = Content {
            status: Life::Trashed,
            ..content(4, "Below it")
        };
        store.put_content(&[gone]).unwrap();
    });
    says(&mut app, WikiEvent::Tree(7));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "place-lost"));
    // Still in the tree, below the overview.
    assert!(is_on_screen(&mut app, format!("tree-row-{id}")));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(label(&mut app, "goes-to").contains("Below the overview"));
    click_id(&mut app, "publish-now");
    assert_eq!(row(&mut app, id).unwrap().parent, Some(1));
}

/// Without a connection someone makes a page and one below it, and goes on writing in the first when
/// Confluence has it.
#[gpui_kit::test]
fn offline_new_page_with_child(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let above = create(&mut app, "Page");
    type_text(&mut app, "Above");
    stored(&mut app);
    let child = create(&mut app, "Page");
    assert_eq!(row(&mut app, child).unwrap().parent, Some(above));
    type_text(&mut app, "Child");
    // Not before the one above it.
    press(&mut app, "secondary-enter");
    settle(&mut app);
    click_id(&mut app, "publish-now");
    assert!(steps(&mut app).is_empty());
    press(&mut app, "escape");
    settle(&mut app);

    with(&mut app, |shell, window, cx| {
        shell.edit_content(above, window, cx)
    });
    press(&mut app, "secondary-enter");
    settle(&mut app);
    click_id(&mut app, "publish-now");
    settle(&mut app);
    with(&mut app, |shell, window, cx| {
        shell.publish_content(child, window, cx)
    });
    settle(&mut app);
    click_id(&mut app, "publish-now");
    settle(&mut app);
    assert_eq!(steps(&mut app), ["create", "publish", "create", "publish"]);

    with(&mut app, |shell, window, cx| {
        shell.edit_content(above, window, cx)
    });
    settle(&mut app);
    assert!(is_editing(&mut app));
    wiki(&mut app, |store| {
        store.put_content(&[content(90, "Above")]).unwrap();
        store
            .put_text(90, &text("Above", vec![line("a")], 1))
            .unwrap();
    });
    says(&mut app, WikiEvent::Made { was: above, id: 90 });
    assert_eq!(main(&mut app), Some(90));
    assert!(is_editing(&mut app), "the editor just goes on");
    with(&mut app, |shell, window, cx| {
        shell.back(window, cx);
        shell.forward(window, cx);
    });
    assert_eq!(main(&mut app), Some(90), "the way there has the new id");
}

#[gpui_kit::test]
fn right_missing(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    assert!(is_on_screen(&mut app, "create-content"));
    assert!(is_on_screen(&mut app, "create-in-space"));
    let allow = |app: &mut TestApp, what: &[&str]| {
        wiki(app, |store| {
            let mut space = store.space(7).unwrap().unwrap();
            space.operations = Some(what.iter().map(|it| it.to_string()).collect());
            store.put_spaces(&[space]).unwrap();
        });
        says(app, WikiEvent::Spaces);
        settle(app);
    };
    allow(&mut app, &["read"]);
    assert!(!is_on_screen(&mut app, "create-content"));
    assert!(!is_on_screen(&mut app, "create-in-space"));
    // The key says why.
    press(&mut app, "c");
    settle(&mut app);
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert!(said.contains("You can't make a page in People"), "{said}");
    assert!(all_drafts(&mut app).is_empty());
    with(&mut app, |shell, window, cx| {
        shell.go(space::blog(7), window, cx)
    });
    assert!(!is_on_screen(&mut app, "new-blog-post"));

    allow(&mut app, &["read", "create blogpost"]);
    assert!(is_on_screen(&mut app, "new-blog-post"));
    click_id(&mut app, "create-content");
    assert!(has_label(&mut app, "Blog post"));
    assert!(!has_label(&mut app, "Folder"));
}

#[gpui_kit::test]
fn two_drafts_untitled(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let mut made = Vec::new();
    for words in ["one", "two"] {
        go(&mut app, 2);
        made.push(create(&mut app, "Page"));
        press(&mut app, "enter");
        type_text(&mut app, words);
        stored(&mut app);
    }
    // Something beside a draft without a title doesn't go below that.
    let third = create(&mut app, "Page");
    assert_eq!(row(&mut app, third).unwrap().parent, Some(2));
    drafts_list(&mut app);
    assert!(row(&mut app, third).is_none());
    assert_eq!(all_drafts(&mut app).len(), 2);
    for id in &made {
        assert!(is_on_screen(&mut app, format!("Drafts-{id}")));
        assert!(is_on_screen(&mut app, format!("tree-row-{id}")));
    }
}

/// The whole way without a pointer.
#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    press(&mut app, "c");
    settle(&mut app);
    let id = main(&mut app).unwrap();
    type_text(&mut app, "Roof");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    // From the comment back past who can see it to where it goes, and there to another page.
    press(&mut app, "shift-tab");
    press(&mut app, "shift-tab");
    press(&mut app, "enter");
    settle(&mut app);
    app.wait(Duration::from_millis(200));
    type_text(&mut app, "li");
    // Only the list goes, and "Change" has the keyboard again.
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "places"));
    assert!(is_on_screen(&mut app, "goes-to"));
    press(&mut app, "enter");
    settle(&mut app);
    app.wait(Duration::from_millis(200));
    type_text(&mut app, "links");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    assert!(label(&mut app, "goes-to").contains("Below Links"));
    assert!(!is_on_screen(&mut app, "places"));
    press(&mut app, "tab");
    press(&mut app, "tab");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(row(&mut app, id).unwrap().parent, Some(3));
    assert_eq!(steps(&mut app), ["create", "publish"]);
}

#[gpui_kit::test]
fn deleted_and_back(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Page");
    type_text(&mut app, "Roof");
    // With the letters that nobody stored yet.
    click_id(&mut app, "more-publishing");
    click_in_menu(&mut app, "Delete draft");
    settle(&mut app);
    assert!(row(&mut app, id).is_none());
    assert_eq!(main(&mut app), Some(2));
    app.wait(Duration::from_secs(1));
    click_id(&mut app, "undo-delete-draft");
    settle(&mut app);
    assert_eq!(row(&mut app, id).unwrap().title, "Roof");
    assert_eq!(main(&mut app), Some(id));
    assert!(is_editing(&mut app));

    // From the list, with the keyboard.
    drafts_list(&mut app);
    let about = label_of(&mut app, format!("Drafts-{id}"));
    assert!(
        about.contains("Not published yet · below Long page"),
        "{about}"
    );
    press(&mut app, "tab");
    with(&mut app, |shell, window, cx| {
        use gpui_kit::Focusable;
        let page = shell.home_page().unwrap();
        page.focus_handle(cx).focus(window, cx);
    });
    assert!(is_on_screen(&mut app, format!("tree-row-{id}")));
    press(&mut app, "delete");
    stored(&mut app);
    assert!(row(&mut app, id).is_none());
    assert!(!is_on_screen(&mut app, format!("Drafts-{id}")));
    assert!(!is_on_screen(&mut app, format!("tree-row-{id}")));
    click_id(&mut app, "undo-delete-draft");
    stored(&mut app);
    assert!(is_on_screen(&mut app, format!("Drafts-{id}")));
    assert!(is_on_screen(&mut app, format!("tree-row-{id}")));
    // And with the mouse on it, which holds back what others change.
    app.window(|window, _| window.activate_window());
    app.wait(Duration::from_secs(1));
    let more = gpui_kit::SharedString::from(format!("draft-more-{id}"));
    app.click(more);
    click_in_menu(&mut app, "Delete draft");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, format!("Drafts-{id}")));
    assert!(!is_on_screen(&mut app, "show-new"));
}

fn label_of(app: &mut TestApp, id: String) -> String {
    let id = gpui_kit::SharedString::from(id);
    app.window(|window, _| window.find(id).label().unwrap().to_string())
}

#[gpui_kit::test]
fn live_doc(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Live doc");
    press(&mut app, "enter");
    type_text(&mut app, "words");
    // Without a title it stays, and says so.
    go(&mut app, 3);
    settle(&mut app);
    assert!(steps(&mut app).is_empty());
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert!(said.contains("still a draft"), "{said}");
    with(&mut app, |shell, window, cx| {
        shell.edit_content(id, window, cx)
    });
    type_text(&mut app, "Live");
    go(&mut app, 3);
    settle(&mut app);
    assert_eq!(steps(&mut app), ["create", "publish"]);
    assert!(row(&mut app, id).unwrap().live);
}

/// Nothing that someone types while a live doc goes to Confluence is lost, or stays behind where
/// nobody can open it.
#[gpui_kit::test]
fn typing_while_it_goes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let title = |app: &mut TestApp, id: u64| {
        let all = wiki(app, |store| store.layers(id).unwrap());
        all.last().unwrap().text.title.clone()
    };
    for closes in [true, false] {
        let before = steps(&mut app).len();
        let id = create(&mut app, "Live doc");
        type_text(&mut app, if closes { "One" } else { "Two" });
        stored(&mut app);
        with(&mut app, |shell, window, cx| {
            use gpui_kit::EntityInputHandler;
            let page = shell.open_page().unwrap();
            let editor = page.read(cx).editor.clone().unwrap();
            editor.update(cx, |it, cx| match closes {
                true => it.close(window, cx),
                false => it.publish(super::edit::How::default(), window, cx),
            });
            let title = editor.read(cx).title.clone();
            title.update(cx, |it, cx| it.replace_text_in_range(None, "s", window, cx));
        });
        stored(&mut app);
        // It stays open, because someone goes on typing.
        assert!(is_editing(&mut app));
        assert_eq!(steps(&mut app).len(), before + if closes { 0 } else { 2 });
        click_id(&mut app, if closes { "close-editor" } else { "only-read" });
        settle(&mut app);
        assert!(!is_editing(&mut app));
        assert_eq!(steps(&mut app).len(), before + 2);
        assert_eq!(title(&mut app, id), if closes { "Ones" } else { "Twos" });
        go(&mut app, 2);
    }
}

/// One that Confluence refused waits for someone, also each time they leave it again.
#[gpui_kit::test]
fn refused_live_doc(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Live doc");
    type_text(&mut app, "Live");
    go(&mut app, 3);
    settle(&mut app);
    let refused = WikiState::Refused(Why::NotAllowed);
    let states = |app: &mut TestApp| {
        let all = wiki(app, |store| store.edits().unwrap());
        all.into_iter().map(|it| it.state).collect::<Vec<_>>()
    };
    wiki(&mut app, |store| {
        store.stand_in_answer(id, &refused, None).unwrap();
    });
    let before = states(&mut app);
    go_to(&mut app, id);
    settle(&mut app);
    go(&mut app, 3);
    settle(&mut app);
    assert!(states(&mut app) == before);
}

/// The side panel lets go of an editor before anything is done with its draft.
#[gpui_kit::test]
fn letters_at_the_side(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    for closes in [true, false] {
        let id = create(&mut app, "Page");
        with(&mut app, |shell, window, cx| {
            shell.open_at_side(id, None, window, cx);
        });
        // Only at the side.
        go_to(&mut app, 3);
        settle(&mut app);
        if side(&mut app) != Some(id) {
            with(&mut app, |shell, window, cx| {
                shell.open_at_side(id, None, window, cx);
            });
        }
        with(&mut app, |shell, window, cx| {
            let page = shell.side_page().unwrap();
            window.defer(cx, move |window, cx| {
                page.update(cx, |page, cx| page.start_edit(window, cx));
            });
        });
        type_text(&mut app, "R");
        let title = with(&mut app, |shell, window, cx| {
            match closes {
                true => shell.close_side(window, cx),
                false => shell.drop_side(cx),
            }
            // Before anything else had a turn.
            let all = shell.wiki.copy.read(|store| store.layers(id));
            let all = all.unwrap().unwrap();
            all.last().map(|it| it.text.title.clone())
        });
        assert_eq!(title.as_deref(), Some("R"));
        assert_eq!(row(&mut app, id).unwrap().title, "R");
        go(&mut app, 2);
    }
}

/// The list of its files is about the draft too, so nobody left it.
#[gpui_kit::test]
fn files_of_a_draft(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let files = |app: &mut TestApp, id: u64| {
        with(app, |shell, window, cx| {
            let id = id.to_string();
            shell.go(Screen::Wiki(WikiScreen::PageFiles { id }), window, cx);
        });
        settle(app);
    };
    let id = create(&mut app, "Page");
    files(&mut app, id);
    assert!(row(&mut app, id).is_some());
    // From there to something else is leaving it, and "Back" goes to neither.
    go(&mut app, 3);
    settle(&mut app);
    assert!(row(&mut app, id).is_none());
    with(&mut app, |shell, window, cx| shell.back(window, cx));
    assert_eq!(main(&mut app), Some(2));

    let id = create(&mut app, "Live doc");
    type_text(&mut app, "Live");
    files(&mut app, id);
    assert!(steps(&mut app).is_empty());
    // Deleted from the tree while its files are on the screen.
    with(&mut app, |shell, _, cx| shell.delete_new_draft(id, cx));
    settle(&mut app);
    assert!(row(&mut app, id).is_none());
    assert_eq!(main(&mut app), Some(2));
}

/// Someone presses "Close", types on, and is gone before the answer.
#[gpui_kit::test]
fn typed_on_and_gone(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    create(&mut app, "Live doc");
    type_text(&mut app, "One");
    stored(&mut app);
    with(&mut app, |shell, window, cx| {
        use gpui_kit::EntityInputHandler;
        let page = shell.open_page().unwrap();
        let editor = page.read(cx).editor.clone().unwrap();
        editor.update(cx, |it, cx| it.close(window, cx));
        let title = editor.read(cx).title.clone();
        title.update(cx, |it, cx| it.replace_text_in_range(None, "s", window, cx));
        let from = super::page::Where::Main;
        shell.open_content(3, None, How::Here, from, window, cx);
    });
    stored(&mut app);
    assert_eq!(steps(&mut app), ["create", "publish"]);
}

/// The copy shuts between the last letters and making the live doc.
#[gpui_kit::test]
fn live_doc_not_made(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Live doc");
    type_text(&mut app, "One");
    go(&mut app, 2);
    with(&mut app, |shell, _, cx| {
        shell.wiki.copy.close();
        shell.put_away(id, true, |_| unreachable!(), cx);
    });
    settle(&mut app);
    assert!(has_label(&mut app, super::edit::NOT_NOW));
}

/// Its old place matters again when it becomes a page in the dialog.
#[gpui_kit::test]
fn blog_post_with_a_lost_place(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 4);
    let id = create(&mut app, "Page");
    type_text(&mut app, "News");
    stored(&mut app);
    wiki(&mut app, |store| {
        store.draft_becomes(id, MakeAs::BlogPost).unwrap().unwrap();
        let gone = Content {
            status: Life::Trashed,
            ..content(4, "Below it")
        };
        store.put_content(&[gone]).unwrap();
    });
    says(&mut app, WikiEvent::Tree(7));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "place-lost"));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "lost-place"));
    click_id(&mut app, "as-page");
    assert!(is_on_screen(&mut app, "lost-place"));
}

/// The same for a draft that Confluence has too: nothing is stored after it went.
#[gpui_kit::test]
fn late_letters_of_a_draft_there(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let draft = Content {
            status: Life::Draft,
            ..content(90, "There")
        };
        store.put_content(&[draft]).unwrap();
        store
            .put_text(90, &text("There", vec![line("a")], 1))
            .unwrap();
    });
    with(&mut app, |shell, window, cx| {
        shell.edit_content(90, window, cx)
    });
    settle(&mut app);
    with(&mut app, |shell, _, _| shell.wiki.copy.close());
    type_text(&mut app, "More ");
    on_page(&mut app, |page, _| page.editor = None);
    settle(&mut app);
    with(&mut app, |shell, _, cx| {
        shell.wiki.copy.open_again();
        shell.delete_unmade(90, cx);
    });
    let late = with(&mut app, |shell, _, _| shell.wiki.copy.drop_late(90));
    assert!(late.is_none(), "nothing comes after it");
    assert_eq!(steps(&mut app).len(), 1);
}

/// The last letters, which the copy couldn't take when the editor closed.
#[gpui_kit::test]
fn deleted_with_late_letters(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Page");
    type_text(&mut app, "Roof");
    stored(&mut app);
    let shuts = |app: &mut TestApp, is_shut: bool| {
        with(app, |shell, _, _| match is_shut {
            true => shell.wiki.copy.close(),
            false => shell.wiki.copy.open_again(),
        });
    };
    shuts(&mut app, true);
    type_text(&mut app, "s");
    on_page(&mut app, |page, _| page.editor = None);
    settle(&mut app);
    // Nothing happens now, and the letters stay.
    with(&mut app, |shell, _, cx| shell.delete_new_draft(id, cx));
    settle(&mut app);
    shuts(&mut app, false);
    assert!(row(&mut app, id).is_some());
    with(&mut app, |shell, _, cx| shell.delete_new_draft(id, cx));
    settle(&mut app);
    assert!(row(&mut app, id).is_none());
    app.wait(Duration::from_secs(1));
    click_id(&mut app, "undo-delete-draft");
    settle(&mut app);
    assert_eq!(row(&mut app, id).unwrap().title, "Roofs");
}

/// "Publish…" asks something for changes to a page too.
#[gpui_kit::test]
fn publish_changes_from_the_list(cx: &mut TestAppContext) {
    let mut app = open(cx);
    with(&mut app, |shell, window, cx| {
        shell.edit_content(2, window, cx)
    });
    settle(&mut app);
    type_text(&mut app, "More ");
    stored(&mut app);
    drafts_list(&mut app);
    app.click("draft-more-2");
    click_in_menu(&mut app, "Publish…");
    settle(&mut app);
    assert!(steps(&mut app).is_empty());
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(steps(&mut app), ["publish"]);
}

/// Something comes in while someone chooses a place.
#[gpui_kit::test]
fn places_while_it_syncs(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    create(&mut app, "Page");
    type_text(&mut app, "Roof");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    click_id(&mut app, "change-place");
    settle(&mut app);
    type_text(&mut app, "l");
    settle(&mut app);
    // After the space and the long page.
    press(&mut app, "down");
    press(&mut app, "down");
    wiki(&mut app, |store| {
        store.put_content(&[content(0, "Lake")]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![0]));
    stored(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    let place = label(&mut app, "goes-to");
    assert!(place.contains("Below Links"), "{place}");
}

#[gpui_kit::test]
fn publish_as(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let id = create(&mut app, "Page");
    type_text(&mut app, "News");
    click_id(&mut app, "more-publishing");
    click_in_menu(&mut app, "Publish as blog post");
    settle(&mut app);
    let make = on_page(&mut app, |page, _| page.first.unwrap().spot.make);
    assert_eq!(make, MakeAs::BlogPost);
    // What was typed is still there, and it isn't in the tree.
    stored(&mut app);
    assert_eq!(row(&mut app, id).unwrap().title, "News");
    assert!(!is_on_screen(&mut app, format!("tree-row-{id}")));
}

#[gpui_kit::test]
fn link_to_a_page_that_isnt_there(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    let missing = format!("{SITE}/wiki/display/HR/Roof+plan");
    follow(&mut app, &missing, How::Here);
    settle(&mut app);
    // The button has the keyboard.
    press(&mut app, "enter");
    settle(&mut app);
    let id = main(&mut app).unwrap();
    assert_eq!(row(&mut app, id).unwrap().title, "Roof plan");
    // The same link goes on with it.
    go(&mut app, 3);
    settle(&mut app);
    let capitals = format!("{SITE}/wiki/display/HR/ROOF+plan");
    follow(&mut app, &capitals, How::Here);
    settle(&mut app);
    assert_eq!(main(&mut app), Some(id));
    assert_eq!(all_drafts(&mut app), [id]);
    // Also when it waits to go.
    press(&mut app, "secondary-enter");
    settle(&mut app);
    click_id(&mut app, "publish-now");
    settle(&mut app);
    go(&mut app, 3);
    follow(&mut app, &missing, How::Here);
    settle(&mut app);
    assert_eq!(main(&mut app), Some(id));
    assert!(!is_on_screen(&mut app, "create-missing"));
}

#[gpui_kit::test]
fn folder_and_smart_link(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    click_id(&mut app, "create-content");
    click_in_menu(&mut app, "Folder");
    settle(&mut app);
    click_id(&mut app, "make-new");
    assert!(steps(&mut app).is_empty(), "without a name");
    type_text(&mut app, "Drawings");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "make-new"));
    assert_eq!(steps(&mut app), ["make"]);

    click_id(&mut app, "create-content");
    click_in_menu(&mut app, "Smart link");
    settle(&mut app);
    type_text(&mut app, "not an address");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "make-new"));
    press(&mut app, "secondary-a");
    type_text(&mut app, "example.com");
    press(&mut app, "tab");
    type_text(&mut app, "Example");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(steps(&mut app), ["make", "make"]);

    // One that waits can be taken back on its own screen.
    let waits = wiki(&mut app, |store| store.edits().unwrap().remove(0));
    assert!(waits.state == WikiState::Waiting);
    go_to(&mut app, waits.content);
    click_id(&mut app, "publish-state");
    click_id(&mut app, "take-back");
    settle(&mut app);
    assert!(row(&mut app, waits.content).is_none());
}

fn go_to(app: &mut TestApp, id: u64) {
    with(app, |shell, window, cx| {
        let from = super::page::Where::Main;
        shell.open_content(id, None, How::Here, from, window, cx);
    });
}

#[gpui_kit::test]
fn from_the_tree(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 3);
    assert!(
        !is_on_screen(&mut app, "create-4"),
        "only under the pointer"
    );
    let hover = |app: &mut TestApp, row: &'static str| {
        point_at(app, row.into());
        settle(app);
    };
    hover(&mut app, "tree-row-2");
    click_id(&mut app, "create-2");
    click_in_menu(&mut app, "Page");
    settle(&mut app);
    let id = main(&mut app).unwrap();
    assert_eq!(row(&mut app, id).unwrap().parent, Some(2));
    hover(&mut app, "tree-row-blog");
    click_id(&mut app, "create-blog");
    let post = main(&mut app).unwrap();
    assert_eq!(row(&mut app, post).unwrap().kind, Kind::Blog);
    assert!(row(&mut app, id).is_none(), "the empty one is gone");
}

#[gpui_kit::test]
fn keys_of_confluence(cx: &mut TestAppContext) {
    let mut app = open(cx);
    go(&mut app, 2);
    press(&mut app, "ctrl-shift-d");
    settle(&mut app);
    let live = main(&mut app).unwrap();
    assert!(is_new(live) && row(&mut app, live).unwrap().live);
    go(&mut app, 2);
    settle(&mut app);
    press(&mut app, "secondary-alt-shift-b");
    settle(&mut app);
    let post = main(&mut app).unwrap();
    assert_eq!(row(&mut app, post).unwrap().kind, Kind::Blog);
}
