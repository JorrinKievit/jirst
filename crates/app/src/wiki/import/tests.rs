use std::{fs, time::Duration};

use gpui_kit::{FileDropEvent, PlatformInput, TestAppContext, test::TestWindowExt};
use jirst_core::{
    edits::is_new,
    wiki::{Content, Life, Node, edits::WikiState},
};

use super::*;
use crate::{
    board::tests::{has_label, is_on_screen, press},
    testing::TestApp,
    wiki::{
        create_tests,
        edit_media_tests::drop_files,
        page_tests::{click_id, content, go, main, open, settle, wiki, with},
        tree::Key,
    },
};

fn copied(cx: &mut TestAppContext) -> TestApp<'_> {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap();
    });
    app
}

fn write(app: &TestApp, name: &str, words: &str) -> PathBuf {
    let path = app.dir.path().join(name);
    fs::write(&path, words).unwrap();
    path
}

fn stored(app: &mut TestApp) {
    app.wait(Duration::from_millis(1100));
    settle(app);
}

fn import(app: &mut TestApp, paths: Vec<PathBuf>) {
    with(app, |shell, window, cx| {
        shell.import_files(paths, None, window, cx)
    });
    stored(app);
}

fn rows(app: &mut TestApp) -> Vec<Node> {
    wiki(app, |store| store.tree(7).unwrap().rows)
}

fn named(app: &mut TestApp, title: &str) -> Option<Node> {
    rows(app).into_iter().find(|it| it.title == title)
}

fn steps(app: &mut TestApp) -> Vec<String> {
    let edits = wiki(app, |store| store.edits().unwrap());
    edits.into_iter().map(|it| it.step).collect()
}

/// One file is a page where someone is, as a draft that opens.
#[gpui_kit::test]
fn one_file(cx: &mut TestAppContext) {
    let mut app = copied(cx);
    go(&mut app, 2);
    let paths = vec![
        write(&app, "roof.md", "# Roof\n\nTiles"),
        write(&app, "notes.txt", "a"),
    ];
    import(&mut app, paths);
    assert!(is_on_screen(&mut app, "import-list"));
    // The text file isn't a page, so it has no line.
    assert!(is_on_screen(&mut app, ("import-line", 0_usize)));
    assert!(!is_on_screen(&mut app, ("import-line", 1_usize)));
    click_id(&mut app, "import-pages");
    stored(&mut app);
    let roof = named(&mut app, "Roof").unwrap();
    assert_eq!((roof.parent, roof.status), (Some(2), Life::Draft));
    assert_eq!(main(&mut app), Some(roof.id));
    assert!(steps(&mut app).is_empty(), "nothing goes to Confluence");
}

/// The second time, the list says that the titles are there.
#[gpui_kit::test]
fn import_twice(cx: &mut TestAppContext) {
    let mut app = copied(cx);
    go(&mut app, 2);
    let path = write(&app, "roof.md", "# Roof\n\nTiles");
    import(&mut app, vec![path.clone()]);
    click_id(&mut app, "import-pages");
    stored(&mut app);
    import(&mut app, vec![path]);
    let said = "Roof. This title is there already, so it becomes Roof (2)";
    assert!(has_label(&mut app, said));
    // Without it there is nothing to import.
    click_id(&mut app, ("import-top", 0_usize));
    click_id(&mut app, "import-pages");
    stored(&mut app);
    assert!(named(&mut app, "Roof (2)").is_none());
    click_id(&mut app, ("import-top", 0_usize));
    click_id(&mut app, "import-pages");
    stored(&mut app);
    assert!(named(&mut app, "Roof (2)").is_some());
}

/// Several go below a page of their own, which only this person sees unless they say otherwise.
#[gpui_kit::test]
fn import_thirty_files(cx: &mut TestAppContext) {
    let mut app = copied(cx);
    go(&mut app, 2);
    let file = |at: usize| write(&app, &format!("{at}.md"), &format!("# Page {at}\n\nWords"));
    let mut paths: Vec<_> = (0..31).map(file).collect();
    import(&mut app, paths.clone());
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert!(said.contains("at most 30"), "{said}");
    paths.pop();
    import(&mut app, paths);
    click_id(&mut app, "import-publish");
    click_id(&mut app, "import-pages");
    stored(&mut app);
    let title = format!("Imported {}", date_text(Utc::now()));
    let group = named(&mut app, &title).unwrap();
    assert_eq!(group.parent, Some(2));
    let below = rows(&mut app);
    let below = below.iter().filter(|it| it.parent == Some(group.id));
    assert_eq!(below.count(), 30);
    let edits = wiki(&mut app, |store| store.edits().unwrap());
    let restricts: Vec<_> = edits.iter().filter(|it| it.step == "restrict").collect();
    assert_eq!(restricts.len(), 1);
    assert_eq!(restricts[0].content, group.id);
    // What is below it only goes after the group, and the group only after that.
    let publish = edits.iter().find(|it| it.step == "publish").unwrap();
    assert!(publish.content == group.id && restricts[0].id < publish.id);
    assert!(edits.iter().all(|it| it.state == WikiState::Waiting));
}

/// A page can be left out, and then it has no title in the list.
#[gpui_kit::test]
fn for_everyone_and_one_left_out(cx: &mut TestAppContext) {
    let mut app = copied(cx);
    go(&mut app, 2);
    let paths = ["a", "b", "c"].map(|it| write(&app, &format!("{it}.md"), &format!("# {it}")));
    import(&mut app, paths.to_vec());
    click_id(&mut app, ("import-top", 1_usize));
    click_id(&mut app, "import-publish");
    click_id(&mut app, "import-only-me");
    click_id(&mut app, "import-pages");
    stored(&mut app);
    let there = ["a", "b", "c"].map(|it| named(&mut app, it).is_some());
    assert_eq!(there, [true, false, true]);
    assert!(!steps(&mut app).contains(&"restrict".to_string()));
}

/// On an empty new page a text is a page. With words in it, it is a file.
#[gpui_kit::test]
fn dropped_on_a_new_page(cx: &mut TestAppContext) {
    let mut app = copied(cx);
    go(&mut app, 2);
    let path = write(&app, "roof.md", "# Roof\n\nTiles");
    let id = create_tests::create(&mut app, "Page");
    assert!(is_new(id));
    drop_files(&mut app, vec![path.clone()]);
    click_id(&mut app, "import-pages");
    stored(&mut app);
    assert!(named(&mut app, "Roof").is_some());
    // The empty one is gone.
    assert!(rows(&mut app).iter().all(|it| it.id != id));
    // This one has words.
    drop_files(&mut app, vec![path]);
    assert!(named(&mut app, "Roof (2)").is_none());
    assert!(!has_label(&mut app, "Pages in these files"));
}

/// On a row it goes below that page, and next to the rows below the overview.
#[gpui_kit::test]
fn dropped_on_the_tree(cx: &mut TestAppContext) {
    let mut app = copied(cx);
    go(&mut app, 3);
    let path = write(&app, "roof.md", "# Roof\n\nTiles");
    let drop_on = |app: &mut TestApp, id: &'static str, is_below: bool| {
        let bounds = app.window(|window, _| window.find(id).bounds());
        let mut position = bounds.center();
        if is_below {
            position.y = bounds.bottom() + gpui_kit::px(40.);
        }
        let paths = gpui_kit::ExternalPaths([path.clone()].into_iter().collect());
        for event in [
            FileDropEvent::Entered { position, paths },
            FileDropEvent::Pending { position },
            FileDropEvent::Submit { position },
        ] {
            app.window(|window, cx| {
                _ = window.dispatch_event(PlatformInput::FileDrop(event), cx);
            });
        }
        stored(app);
        click_id(app, "import-pages");
        stored(app);
    };
    drop_on(&mut app, "tree-row-2", false);
    assert_eq!(named(&mut app, "Roof").unwrap().parent, Some(2));
    drop_on(&mut app, "tree-row-3", true);
    assert_eq!(named(&mut app, "Roof (2)").unwrap().parent, Some(1));

    // Where nothing may be made, there is no dialog.
    wiki(&mut app, |store| {
        let closed = Content {
            operations: Some(Vec::new()),
            ..content(2, "Long page")
        };
        store.put_content(&[closed]).unwrap();
    });
    with(&mut app, |shell, window, cx| {
        let files = gpui_kit::ExternalPaths([path.clone()].into_iter().collect());
        let tree = shell.wiki.tree.clone().unwrap();
        window.defer(cx, move |window, cx| {
            tree.update(cx, |tree, cx| {
                tree.import_below(Key::Content(2), &files, window, cx)
            });
        });
    });
    stored(&mut app);
    assert!(!is_on_screen(&mut app, "import-pages"));
    let said = with(&mut app, |shell, _, _| shell.last_said());
    assert!(said.contains("doesn't let you make"), "{said}");
}

/// The reasons can be read with only the keyboard when there is nothing to choose.
#[gpui_kit::test]
fn nothing_to_import(cx: &mut TestAppContext) {
    let mut app = copied(cx);
    go(&mut app, 2);
    let paths = (0..30).map(|at| write(&app, &format!("{at}.txt"), "a"));
    let paths: Vec<_> = paths.collect();
    import(&mut app, paths);
    press(&mut app, "tab");
    let is_there = |app: &mut TestApp| {
        app.window(|window, _| window.find("import-list").focused() == Some(true))
    };
    for _ in 0..5 {
        if !is_there(&mut app) {
            press(&mut app, "tab");
        }
    }
    assert!(is_there(&mut app));
}
