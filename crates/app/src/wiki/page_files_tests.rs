//! The files of a page and of a space: the list, adding to it and changing what is in it.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::{
    ClipboardEntry, ClipboardItem, Entity, Focusable, Image, ImageFormat, Role, TestAppContext,
    component::WindowExt,
    test::{TestQueryExt, TestWindowExt},
};
use jirst_core::wiki::{
    Asked, FileOf, FilesOf, WikiEvent,
    calls::files::FileVersion,
    edits::{FileBytes, FileChange, FileRow, Why, WikiState},
};

use super::{
    media_tests::{Fake, file, media, names_in, png, single},
    page_files::{FilesPage, commands},
    page_tests::{
        click_id, content, go, line, open, resize, says, settle, text, version, wiki, with,
    },
    screens::WikiScreen,
};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    panel::tests::files::{copy_files, drop_on, hold, on_disk},
    screens::Screen,
    testing::TestApp,
};

/// The list of files on the screen.
fn page(app: &mut TestApp) -> Entity<FilesPage> {
    with(app, |shell, _, _| {
        shell.screens.view().unwrap().downcast().unwrap()
    })
}

fn rows(app: &mut TestApp) -> Vec<FileRow> {
    let mut all = Vec::new();
    wiki(app, |store| {
        all = store.file_rows(FilesOf::Page(5)).unwrap()
    });
    all.sort_by(|a, b| a.file.name.cmp(&b.file.name));
    all
}

fn names(app: &mut TestApp) -> Vec<String> {
    rows(app).into_iter().map(|it| it.file.name).collect()
}

/// What a screen reader hears for the lines, from top to bottom.
fn lines(app: &mut TestApp) -> Vec<String> {
    app.window(|window, _| {
        let all = (0..200).map_while(|at| window.try_find(("file-row", at as usize)));
        all.filter_map(|it| it.label().map(|it| it.to_string()))
            .collect()
    })
}

fn starts(app: &mut TestApp) -> Vec<String> {
    let first = |it: String| it.split(',').next().unwrap().to_string();
    lines(app).into_iter().map(first).collect()
}

/// Page 5 with these files, and their list on the screen.
fn list_of<'a>(cx: &'a mut TestAppContext, files: Vec<FileOf>) -> (TestApp<'a>, Arc<Fake>) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store
            .put_content(&[content(5, "Slate"), content(6, "Roof")])
            .unwrap();
        let blocks = vec![single(media(1, "a.png")), line("Below it")];
        store.put_text(5, &text("Slate", blocks, 1)).unwrap();
        store.put_files(&files).unwrap();
    });
    let fake = Arc::new(Fake::default());
    for file in &files {
        fake.has(&file.id, png());
    }
    show(&mut app, WikiScreen::PageFiles { id: "5".into() }, &fake);
    (app, fake)
}

fn show(app: &mut TestApp, screen: WikiScreen, fake: &Arc<Fake>) {
    with(app, |shell, window, cx| {
        shell.go(Screen::Wiki(screen), window, cx)
    });
    let (page, ask) = (page(app), fake.clone());
    let downloads = app.dir.path().join("Downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    page.update(app.cx, |page, cx| {
        page.media().update(cx, |media, _| {
            media.ask = Some(ask);
            media.downloads = Some(downloads);
        });
        page.show(cx);
    });
    settle(app);
}

fn downloads(app: &TestApp) -> PathBuf {
    app.dir.path().join("Downloads")
}

fn answer(app: &mut TestApp, state: WikiState) {
    wiki(app, |store| store.stand_in_answer(5, &state, None).unwrap());
    says(app, WikiEvent::Edits);
    settle(app);
}

fn menu(app: &mut TestApp, name: &str, choose: &str) {
    click_label(app, &format!("More actions for {name}"));
    settle(app);
    click_in_menu(app, choose);
    settle(app);
}

fn some() -> Vec<FileOf> {
    let about = |size, by: &str, comment: &str| jirst_core::wiki::AboutFile {
        size: Some(size),
        by: Some(by.into()),
        comment: comment.into(),
    };
    vec![
        FileOf {
            about: about(48_000, "kim", ""),
            ..file(1, "a.png", "image/png")
        },
        FileOf {
            about: about(3_000_000, "sam", "Signed"),
            version: version(3),
            ..file(2, "Contract.pdf", "application/pdf")
        },
        FileOf {
            about: about(9, "kim", ""),
            version: version(2),
            ..file(3, "notes.txt", "text/plain")
        },
    ]
}

#[gpui_kit::test]
fn sort_and_filter(cx: &mut TestAppContext) {
    let (mut app, fake) = list_of(cx, some());
    assert!(has_label(&mut app, "Open Slate"));
    // Last changed first.
    assert_eq!(starts(&mut app), ["Contract.pdf", "notes.txt", "a.png"]);
    let first = lines(&mut app).remove(0);
    for part in ["Sam", "version 3", "Signed", "MB"] {
        assert!(first.contains(part), "{first}");
    }
    // Only the picture is fetched.
    assert_eq!(fake.asked(), ["att1 1"]);

    click_id(&mut app, "files-sort");
    click_in_menu(&mut app, "Name");
    assert_eq!(starts(&mut app), ["a.png", "Contract.pdf", "notes.txt"]);
    click_id(&mut app, "files-sort");
    click_in_menu(&mut app, "Size");
    assert_eq!(starts(&mut app), ["Contract.pdf", "a.png", "notes.txt"]);
    click_id(&mut app, "files-sort");
    click_in_menu(&mut app, "Changed by");
    assert_eq!(starts(&mut app), ["a.png", "notes.txt", "Contract.pdf"]);

    click_id(&mut app, "files-Images");
    assert_eq!(starts(&mut app), ["a.png"]);
    click_id(&mut app, "files-All");
    click_label(&mut app, "Search files");
    type_text(&mut app, "TRACT con");
    settle(&mut app);
    assert_eq!(starts(&mut app), ["Contract.pdf"]);
    type_text(&mut app, "x");
    settle(&mut app);
    assert!(has_label(&mut app, "No files like that"));
}

/// Labels only come when someone opens the list, and what changed here stays on top of them.
#[gpui_kit::test]
fn labels(cx: &mut TestAppContext) {
    let (mut app, fake) = list_of(cx, some());
    assert!(!is_on_screen(&mut app, "files-label"));
    // It couldn't get them, and that isn't the same as none.
    assert!(!is_on_screen(&mut app, "no-labels"));
    fake.fails(Some(Asked::Offline));
    page(&mut app).update(app.cx, |page, cx| page.show(cx));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "no-labels"));
    fake.fails(None);
    *fake.labels.lock().unwrap() = vec![
        ("att1".into(), vec!["roof".into()]),
        ("att2".into(), vec!["legal".into(), "roof".into()]),
    ];
    with(&mut app, |shell, window, cx| {
        let screen = WikiScreen::SpaceFiles { space: "7".into() };
        shell.go(Screen::Wiki(screen), window, cx)
    });
    show(
        &mut app,
        WikiScreen::SpaceFiles { space: "7".into() },
        &fake,
    );
    assert_eq!(starts(&mut app).len(), 3);
    assert!(lines(&mut app)[0].contains("Slate"));
    // Nobody adds a file to a space.
    assert!(!is_on_screen(&mut app, "add-files"));
    click_id(&mut app, "files-label");
    click_in_menu(&mut app, "legal");
    settle(&mut app);
    assert_eq!(starts(&mut app), ["Contract.pdf"]);
    menu(&mut app, "Contract.pdf", "Open its page");
    let now = with(&mut app, |shell, _, cx| {
        shell.open_page().map(|it| it.read(cx).id)
    });
    assert_eq!(now, Some(5));
}

#[gpui_kit::test]
fn older_versions(cx: &mut TestAppContext) {
    let (mut app, fake) = list_of(cx, some());
    click_label(&mut app, "More actions for Contract.pdf");
    settle(&mut app);
    click_in_menu(&mut app, "Show older versions");
    settle(&mut app);
    // Without a connection it says so, and a press asks again.
    let said = "Contract.pdf, The older versions need a connection. Try again";
    assert_eq!(lines(&mut app)[1], said);
    let all = [3, 2, 1].map(|number| FileVersion {
        version: version(number),
        by: Some("kim".into()),
        comment: match number {
            2 => "Half of it".into(),
            _ => String::new(),
        },
    });
    let all = Vec::from(all);
    fake.versions.lock().unwrap().insert("att2".into(), all);
    click_label(&mut app, said);
    settle(&mut app);
    let now = lines(&mut app);
    assert_eq!(now.len(), 5);
    assert!(now[1].starts_with("Contract.pdf, Version 2 by Kim"));
    assert!(now[1].ends_with("Half of it"));
    fake.asked();
    menu(&mut app, "version 2 of Contract.pdf", "Download");
    assert!(fake.asked().contains(&"att2 2".to_string()));
    assert_eq!(names_in(&downloads(&app)), ["Contract.pdf"]);
    // A new version comes while they are open: the one it replaces is there at once.
    let mut now = some().remove(1);
    now.version = version(4);
    wiki(&mut app, |store| store.put_files(&[now]).unwrap());
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    let all = lines(&mut app);
    let places = all.iter().filter(|it| it.contains(", Version "));
    let places: Vec<_> = places.map(|it| it.split(" by ").next().unwrap()).collect();
    let expected = [3, 2, 1].map(|it| format!("Contract.pdf, Version {it}"));
    assert_eq!(places, expected);
    // The keys do the same.
    press(&mut app, "left");
    settle(&mut app);
    assert_eq!(lines(&mut app).len(), 3);
    press(&mut app, "right");
    settle(&mut app);
    assert_eq!(lines(&mut app).len(), 6);
    click_label(&mut app, "Hide older versions of Contract.pdf");
    settle(&mut app);
    assert_eq!(lines(&mut app).len(), 3);
}

#[gpui_kit::test]
fn adding(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, some());
    let plan = on_disk(&app, "plan.txt", b"plan");
    let again = on_disk(&app, "A.PNG", &png());
    hold(&mut app, "wiki-files", std::slice::from_ref(&plan));
    assert!(is_on_screen(&mut app, "drop-on-files"));
    drop_on(&mut app, "wiki-files", std::slice::from_ref(&plan));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "drop-on-files"));
    // One that isn't there goes without a question.
    let all = ["Contract.pdf", "a.png", "notes.txt", "plan.txt"];
    assert_eq!(names(&mut app), all);
    assert!(lines(&mut app).contains(&"plan.txt, Waiting to upload".to_string()));

    copy_files(&mut app, vec![again]);
    press(&mut app, "secondary-v");
    settle(&mut app);
    assert!(has_label(&mut app, "Keep both"));
    click_label(&mut app, "Keep both");
    settle(&mut app);
    assert_eq!(names(&mut app).len(), 5);
    press(&mut app, "secondary-v");
    settle(&mut app);
    click_label(&mut app, "Add as new version");
    settle(&mut app);
    // The same row, with something to do.
    assert_eq!(names(&mut app).len(), 5);
    let is_a = |it: &&FileRow| it.file.id == "att1";
    assert_eq!(rows(&mut app).iter().find(is_a).unwrap().edits.len(), 1);

    let picture = ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, png()));
    let entries = vec![picture];
    app.cx.write_to_clipboard(ClipboardItem { entries });
    press(&mut app, "secondary-v");
    settle(&mut app);
    assert!(names(&mut app).iter().any(|it| it.starts_with("image-")));

    // A folder isn't a file.
    let folder = app.dir.path().join("theirs");
    let before = app.window(|window, cx| window.notifications(cx).len());
    drop_on(&mut app, "wiki-files", &[folder]);
    settle(&mut app);
    let after = app.window(|window, cx| window.notifications(cx).len());
    assert_eq!((names(&mut app).len(), after), (6, before + 1));
}

/// The page itself takes files too, and one that nobody may add to says so.
#[gpui_kit::test]
fn on_the_page(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, some());
    let plan = on_disk(&app, "plan.txt", b"plan");
    go(&mut app, 5);
    settle(&mut app);
    let all = with(&mut app, |shell, _, cx| commands(shell, cx));
    let has = |name: &str| all.iter().any(|it| it.name == name);
    assert!(has("Files of this page") && has("Add files to this page"));
    copy_files(&mut app, vec![plan.clone()]);
    press(&mut app, "secondary-v");
    settle(&mut app);
    assert_eq!(names(&mut app).len(), 4);
    // Nothing on the page shows it, so a message does.
    assert_eq!(heard(&mut app), 1);
    let roof = on_disk(&app, "roof.txt", b"roof");
    hold(&mut app, "page", std::slice::from_ref(&roof));
    assert!(is_on_screen(&mut app, "drop-on-page"));
    drop_on(&mut app, "page", &[roof]);
    settle(&mut app);
    assert_eq!((names(&mut app).len(), heard(&mut app)), (5, 2));
    // Neither does it show that Confluence refused it, much later.
    answer(&mut app, WikiState::Refused(Why::TooLarge));
    assert_eq!(heard(&mut app), 3);
    says(&mut app, WikiEvent::Edits);
    settle(&mut app);
    assert_eq!(heard(&mut app), 3);

    wiki(&mut app, |store| {
        let page = jirst_core::wiki::Content {
            operations: Some(vec!["read page".into()]),
            ..content(5, "Slate")
        };
        store.put_content(&[page]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    let all = with(&mut app, |shell, _, cx| commands(shell, cx));
    assert!(!all.iter().any(|it| it.name == "Add files to this page"));
    press(&mut app, "secondary-v");
    settle(&mut app);
    assert_eq!((names(&mut app).len(), heard(&mut app)), (5, 4));
    with(&mut app, |shell, window, cx| {
        let screen = WikiScreen::PageFiles { id: "5".into() };
        shell.go(Screen::Wiki(screen), window, cx)
    });
    drop_on(&mut app, "wiki-files", &[plan]);
    settle(&mut app);
    assert_eq!(names(&mut app).len(), 5);
}

fn heard(app: &mut TestApp) -> usize {
    app.window(|window, cx| window.notifications(cx).len())
}

/// The files in the details have a way in and a way to the whole list.
#[gpui_kit::test]
fn from_the_details(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, some());
    let plan = on_disk(&app, "plan.txt", b"plan");
    go(&mut app, 5);
    click_id(&mut app, "page-details");
    settle(&mut app);
    resize(&mut app, 1200., 2000.);
    click_id(&mut app, "details-add-files");
    assert!(app.cx.did_prompt_for_paths());
    app.cx.simulate_path_prompt_response(|_| Some(vec![plan]));
    settle(&mut app);
    assert_eq!(names(&mut app).len(), 4);
    assert!(has_label(&mut app, "plan.txt, waiting"));
    click_id(&mut app, "details-all-files");
    settle(&mut app);
    assert_eq!(starts(&mut app).len(), 4);
}

/// Another change than adding: what was refused stays until someone answers.
#[gpui_kit::test]
fn refused_rename(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, some());
    let rename = |app: &mut TestApp| {
        menu(app, "notes.txt", "Properties");
        press(app, "secondary-a");
        type_text(app, "b.txt");
        press(app, "enter");
        settle(app);
        answer(app, WikiState::Refused(Why::FileTaken));
    };
    rename(&mut app);
    let line = "notes.txt, The page has another file called b.txt";
    assert!(lines(&mut app).contains(&line.to_string()));
    click_label(&mut app, "Try again: notes.txt");
    settle(&mut app);
    assert!(lines(&mut app).contains(&"b.txt, Saving…".to_string()));
    answer(&mut app, WikiState::Refused(Why::FileTaken));
    click_label(&mut app, "Discard: notes.txt");
    settle(&mut app);
    assert!(rows(&mut app).iter().all(|it| it.edits.is_empty()));
}

/// It was refused right before Jirst closed.
#[gpui_kit::test]
fn refused_before_a_restart(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, some());
    wiki(&mut app, |store| {
        let now = chrono::Utc::now();
        store.delete_file("att1", now).unwrap();
        let refused = WikiState::Refused(Why::NotAllowed);
        store.stand_in_answer(5, &refused, None).unwrap();
    });
    app.restart();
    settle(&mut app);
    assert_eq!(heard(&mut app), 1);
    app.restart();
    settle(&mut app);
    assert_eq!(heard(&mut app), 0);
}

/// A page with a file that someone else deleted, while a new version and a new name wait.
fn gone(cx: &mut TestAppContext) -> TestApp<'_> {
    let (mut app, _) = list_of(cx, some());
    wiki(&mut app, |store| {
        let (now, bytes) = (chrono::Utc::now(), FileBytes::Here(b"new"));
        store.add_version(&some()[2], bytes, now).unwrap();
        let new = FileChange {
            name: Some("b.txt".into()),
            ..FileChange::default()
        };
        store.change_file("att3", new, now).unwrap().unwrap();
        store.remove_files(&["att3".into()]).unwrap();
    });
    answer(&mut app, WikiState::Refused(Why::FileGone));
    app
}

#[gpui_kit::test]
fn gone_and_added_again(cx: &mut TestAppContext) {
    let mut app = gone(cx);
    click_label(&mut app, "Add as a new file: notes.txt");
    settle(&mut app);
    let all = lines(&mut app);
    let new = "notes.txt, Waiting to upload".to_string();
    assert!(all.contains(&new), "{all:?}");
}

#[gpui_kit::test]
fn gone_and_discarded(cx: &mut TestAppContext) {
    let mut app = gone(cx);
    assert_eq!(starts(&mut app).len(), 3);
    // With everything about it.
    menu(&mut app, "notes.txt", "Discard");
    assert_eq!(starts(&mut app).len(), 2);
    let mut left = 1;
    wiki(&mut app, |store| left = store.edits().unwrap().len());
    assert_eq!(left, 0);
}

#[gpui_kit::test]
fn properties(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, some());
    menu(&mut app, "a.png", "Properties");
    let warning = "Name, The page shows this file, and loses it when the name changes.";
    assert!(has_label(&mut app, warning));
    press(&mut app, "secondary-a");
    type_text(&mut app, "NOTES.txt");
    press(&mut app, "enter");
    settle(&mut app);
    // It stays open with the reason.
    assert!(is_on_screen(&mut app, "file-name"));
    assert_eq!(names(&mut app)[1], "a.png");
    press(&mut app, "secondary-a");
    type_text(&mut app, "b.png");
    click_id(&mut app, "file-labels");
    type_text(&mut app, "Roof, slate roof");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "file-name"));
    let all = rows(&mut app);
    let row = all.iter().find(|it| it.file.id == "att1").unwrap();
    assert_eq!(row.file.name, "b.png");
    assert_eq!(row.labels, ["roof", "slate"]);
}

#[gpui_kit::test]
fn moving(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, some());
    menu(&mut app, "notes.txt", "Move to another page");
    assert!(is_on_screen(&mut app, "move-file"));
    type_text(&mut app, "roof");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "move-file"));
    assert_eq!(names(&mut app), ["Contract.pdf", "a.png"]);
    assert_eq!(starts(&mut app).len(), 2);
    wiki(&mut app, |store| {
        let there = store.file_rows(FilesOf::Page(6)).unwrap();
        assert_eq!((there[0].file.page, there[0].on), (6, 5));
    });
}

#[gpui_kit::test]
fn deleted_but_used(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, some());
    let says_used = |app: &mut TestApp| {
        app.window(|window, _| {
            let all = window.find_all_by_role(Role::AlertDialog).into_iter();
            let mut all = all.filter_map(|it| it.description().map(|it| it.to_string()));
            all.any(|it| it.starts_with("The page shows this file"))
        })
    };
    menu(&mut app, "notes.txt", "Delete");
    assert!(!says_used(&mut app));
    click_label(&mut app, "Cancel");
    settle(&mut app);
    assert_eq!(names(&mut app).len(), 3);
    menu(&mut app, "a.png", "Delete");
    assert!(says_used(&mut app));
    click_label(&mut app, "Delete");
    settle(&mut app);
    assert_eq!(names(&mut app), ["Contract.pdf", "notes.txt"]);
    assert_eq!(starts(&mut app).len(), 2);
}

#[gpui_kit::test]
fn what_is_on_its_way(cx: &mut TestAppContext) {
    let (mut app, _) = list_of(cx, vec![]);
    // Unknown isn't the same as none.
    assert!(has_label(&mut app, "Still getting the files"));
    wiki(&mut app, |store| {
        store.set_setting("sync.files_done", "yes").unwrap()
    });
    says(&mut app, WikiEvent::Changed(vec![]));
    settle(&mut app);
    assert!(has_label(&mut app, "No files yet"));
    let plan = on_disk(&app, "plan.txt", b"plan");
    drop_on(&mut app, "wiki-files", &[plan]);
    settle(&mut app);
    let edit = rows(&mut app)[0].edits[0].id;
    answer(&mut app, WikiState::Sending);
    assert_eq!(lines(&mut app), ["plan.txt, Uploading…"]);
    says(&mut app, WikiEvent::Uploading { edit, percent: 40 });
    settle(&mut app);
    assert_eq!(lines(&mut app), ["plan.txt, Uploading 40%"]);

    answer(&mut app, WikiState::Refused(Why::TooLarge));
    assert!(lines(&mut app)[0].contains("100 MB"));
    click_label(&mut app, "Try again: plan.txt");
    settle(&mut app);
    assert_eq!(lines(&mut app), ["plan.txt, Waiting to upload"]);

    // The file changed on this computer, so trying again can't help.
    answer(&mut app, WikiState::Refused(Why::FileChanged));
    assert!(!has_label(&mut app, "Try again: plan.txt"));
    click_label(&mut app, "Discard: plan.txt");
    settle(&mut app);
    assert!(has_label(&mut app, "No files yet"));
}

#[gpui_kit::test]
fn save_all(cx: &mut TestAppContext) {
    let (mut app, fake) = list_of(cx, some());
    click_id(&mut app, "save-files");
    settle(&mut app);
    let folder = downloads(&app);
    assert_eq!(names_in(&folder), ["Slate"]);
    assert_eq!(names_in(&folder.join("Slate")).len(), 3);
    // Only what the list shows.
    click_label(&mut app, "Search files");
    type_text(&mut app, "nothing like this");
    settle(&mut app);
    click_id(&mut app, "save-files");
    settle(&mut app);
    assert_eq!(names_in(&folder), ["Slate"]);
    press(&mut app, "secondary-a");
    press(&mut app, "backspace");
    click_id(&mut app, "files-Images");
    click_id(&mut app, "save-files");
    settle(&mut app);
    assert_eq!(names_in(&folder.join("Slate (1)")), ["a.png"]);
    // What is on this computer doesn't need a connection. A new version does.
    click_id(&mut app, "files-All");
    wiki(&mut app, |store| {
        let newer = FileOf {
            version: version(9),
            ..some().remove(2)
        };
        store.put_files(&[newer]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    fake.fails(Some(Asked::Offline));
    click_id(&mut app, "save-files");
    settle(&mut app);
    let mut saved = names_in(&folder.join("Slate (2)"));
    saved.sort();
    assert_eq!(saved, ["Contract.pdf", "a.png"]);
}

/// Without a mouse, and with more files than fit.
#[gpui_kit::test]
fn hundred_files(cx: &mut TestAppContext) {
    let files = (0..100).map(|at| file(100 + at, &format!("{at:03}.txt"), "text/plain"));
    let (mut app, _) = list_of(cx, files.collect());
    // Only what is in view is drawn.
    assert!(lines(&mut app).len() < 40);
    click_id(&mut app, "files-sort");
    click_in_menu(&mut app, "Name");
    // The first Tab stop of the list, wherever the keyboard was.
    let list = page(&mut app);
    with(&mut app, |_, window, cx| {
        list.focus_handle(cx).focus(window, cx)
    });
    press(&mut app, "end");
    settle(&mut app);
    assert!(is_on_screen(&mut app, ("file-row", 99usize)));
    press(&mut app, "delete");
    settle(&mut app);
    assert!(has_label(&mut app, "Delete"));
    click_label(&mut app, "Delete");
    settle(&mut app);
    assert_eq!(names(&mut app).len(), 99);
    // Sync brings one, and the keyboard stays where it is.
    press(&mut app, "home");
    settle(&mut app);
    wiki(&mut app, |store| {
        store
            .put_files(&[file(900, "000 first.txt", "text/plain")])
            .unwrap()
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    press(&mut app, "delete");
    settle(&mut app);
    click_label(&mut app, "Delete");
    settle(&mut app);
    assert!(!names(&mut app).contains(&"000.txt".to_string()));
}
