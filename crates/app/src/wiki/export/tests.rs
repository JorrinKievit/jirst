use std::path::PathBuf;

use gpui_kit::{Entity, TestAppContext, test::TestWindowExt};
use jirst_core::wiki::{About, Content};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{click_in_menu, has_label, is_on_screen, press},
    testing::TestApp,
    wiki::{
        page_tests::{
            at as page_at, click_id, content, go, line, open, settle, text, version, wiki, with,
        },
        tree::Key,
    },
};

fn form(app: &mut TestApp, ids: Vec<u64>) -> Entity<ExportForm> {
    with(app, |shell, window, cx| {
        shell.open_export_form(ids, false, window, cx)
    })
    .unwrap()
}

fn at<R>(
    app: &mut TestApp,
    form: &Entity<ExportForm>,
    act: impl FnOnce(&mut ExportForm, &mut Window, &mut Context<ExportForm>) -> R,
) -> R {
    let done = app.window(|window, cx| form.update(cx, |form, cx| act(form, window, cx)));
    settle(app);
    done
}

/// As a folder of HTML, which a test can read.
fn in_folder(app: &mut TestApp, form: &Entity<ExportForm>, name: &str) -> PathBuf {
    click_id(app, "export-html");
    click_id(app, "export-zip");
    let path = app.dir.path().join(name);
    let to = path.clone();
    at(app, form, |form, window, cx| form.export(window, cx));
    app.cx.simulate_new_path_selection(move |_| Some(to));
    settle(app);
    path
}

fn names(folder: &Path) -> Vec<String> {
    let all = fs::read_dir(folder).unwrap();
    let all = all.map(|it| it.unwrap().file_name().to_string_lossy().into_owned());
    let mut all: Vec<_> = all.collect();
    all.sort();
    all
}

fn halves(app: &TestApp) -> usize {
    let all = names(app.dir.path());
    all.iter().filter(|it| it.ends_with(".part")).count()
}

fn put(app: &mut TestApp, page: Content, blocks: Vec<Value>) {
    wiki(app, |store| {
        let text = text(&page.title, blocks, 1);
        let id = page.id;
        store.put_content(&[page]).unwrap();
        store.put_text(id, &text).unwrap();
    });
}

fn below(id: u64, parent: u64, title: &str) -> Content {
    Content {
        parent: Some(parent),
        ..content(id, title)
    }
}

/// With what is below them, and what can't come along.
#[gpui_kit::test]
fn what_goes_along(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let database = Content {
            kind: Kind::Database,
            ..below(5, 2, "Entries")
        };
        let draft = Content {
            status: Life::Draft,
            ..below(6, 2, "Half")
        };
        let folder = Content {
            kind: Kind::Folder,
            ..below(7, 4, "Folder")
        };
        let all = [database, draft, folder, below(8, 7, "Deep")];
        store.put_content(&all).unwrap();
        let of = |ids: &[u64], with_below| {
            let found = find(store, ids, with_below).unwrap();
            let pages = found.pages.iter().map(|it| (it.id, it.level)).collect();
            (pages, found.others, found.drafts, found.without_text)
        };
        assert_eq!(of(&[2], false), (vec![(2, 0)], 0, 0, 0));
        let all = vec![(2, 0), (4, 1), (7, 2), (8, 3)];
        assert_eq!(of(&[2], true), (all, 1, 1, 1));
        // Not twice, and in the order of the tree.
        assert_eq!(of(&[3, 4, 2], true).0.len(), 5);
        assert_eq!(of(&[3, 4], false).0, [(4, 0), (3, 0)]);
        // The overview has the whole space.
        assert_eq!(of(&[1], true).0.len(), 6);
    });
    let folder = form(&mut app, vec![7]);
    let said = "1 page and 1 folder. Jirst doesn't have the text of 1 of them yet, and the file \
                says so.";
    assert_eq!(at(&mut app, &folder, |form, _, _| form.about()), said);
    press(&mut app, "escape");
    settle(&mut app);
    form(&mut app, vec![2]);
    assert!(has_label(&mut app, "1 page."));
    click_id(&mut app, "export-below");
    let said = "3 pages and 1 folder. Jirst doesn't have the text of 1 of them yet, and the file says so. \
                1 database, whiteboard or other item stays out. 1 draft stays out.";
    assert!(has_label(&mut app, said));
}

/// What is there is in the HTML, and the rest is named.
#[gpui_kit::test]
fn picture_missing_and_macro_offline(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let picture = json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": {
        "id": "nowhere", "type": "file", "collection": "contentId-2", "alt": "roof.png"}}]});
    let of_an_app = json!({"type": "extension", "attrs": {
        "extensionType": "com.example.app", "extensionKey": "clock", "parameters": {}}});
    let contents = json!({"type": "extension", "attrs": {
        "extensionType": "com.atlassian.confluence.macro.core", "extensionKey": "children",
        "parameters": {"macroParams": {}}}});
    let blocks = vec![line("Words <here>"), picture, of_an_app, contents];
    put(&mut app, content(2, "Long page"), blocks);
    let form = form(&mut app, vec![2]);
    let path = in_folder(&mut app, &form, "Long page");
    let html = fs::read_to_string(path.join("Long page.html")).unwrap();
    assert!(html.contains("Words &lt;here&gt;"), "{html}");
    // The children of the page, which the copy knows.
    assert!(html.contains("Below it"), "{html}");
    let lines = at(&mut app, &form, |form, _, _| match &form.stage {
        Stage::Saved(_, lines) => lines.clone(),
        _ => panic!("nothing was left out"),
    });
    assert!(lines.iter().any(|it| it.contains("roof.png")), "{lines:?}");
    assert!(lines.iter().any(|it| it.contains("clock")), "{lines:?}");
    assert!(is_on_screen(&mut app, "export-left-out"));
    assert_eq!(halves(&app), 0);
    // The button that said "Stop" closes it.
    click_id(&mut app, "export-main");
    assert!(!is_on_screen(&mut app, "export-main"));
}

#[gpui_kit::test]
fn stop_halfway(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let form = form(&mut app, vec![1]);
    for format in [Format::Word, Format::Html, Format::Markdown] {
        for as_zip in [true, false] {
            let path = app.dir.path().join("stopped");
            let to = path.clone();
            at(&mut app, &form, |form, window, cx| {
                (form.choice.format, form.choice.as_zip) = (format, as_zip);
                form.write(to, window, cx);
                form.stop(cx);
            });
            assert!(!path.exists() && halves(&app) == 0, "{format:?}");
            assert!(at(&mut app, &form, |form, _, _| {
                matches!(form.stage, Stage::Choosing) && form.problem.is_none()
            }));
        }
    }
    // Closing the dialog stops it too. Nothing else may keep it alive.
    let path = app.dir.path().join("closed");
    let to = path.clone();
    let progress = app.window(|window, cx| {
        form.update(cx, |form, cx| {
            form.write(to, window, cx);
            let Stage::Busy(progress, _) = &form.stage else {
                panic!("it doesn't run");
            };
            progress.clone()
        })
    });
    drop(form);
    press(&mut app, "escape");
    settle(&mut app);
    assert!(progress.is_stopped() && !path.exists());
}

/// At the first picture, when a part of the pages is written.
#[test]
fn stop_at_a_picture() {
    let dir = tempfile::tempdir().unwrap();
    let picture = |id: &str| {
        json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": {
            "id": id, "type": "file", "collection": "", "alt": "a.png"}}]})
    };
    let page = |id: u64| ExportPage {
        id,
        space: "HR".into(),
        title: format!("Page {id}"),
        level: 0,
        doc: json!({"type": "doc", "version": 1,
            "content": [line("Words"), picture(&format!("picture-{id}"))]}),
        macros: Vec::new(),
        files: HashMap::new(),
        comments: Vec::new(),
    };
    for format in Format::ALL {
        for as_zip in [true, false] {
            let progress = Progress::default();
            let bytes = |_: &str| {
                progress.stop.store(true, Relaxed);
                None
            };
            let options = Options {
                contents: true,
                page_break: true,
                paper: Paper::A4,
                landscape: false,
                comments: false,
            };
            let pack = Pack {
                site: SiteUrl::parse("https://example.atlassian.net").unwrap(),
                pages: vec![page(1), page(2)],
                options,
                links: HashMap::new(),
                bytes: &bytes,
            };
            let choice = Choice {
                format,
                with_below: false,
                as_zip,
                options,
            };
            let written = write(choice, &pack, &dir.path().join("Pages"), &progress);
            assert!(written.is_err(), "{format:?}");
            assert!(names(dir.path()).is_empty(), "{format:?}");
        }
    }
}

/// Replies are below what they answer, and resolved with it. One whose parent is gone stays.
#[gpui_kit::test]
fn comments_in_talks(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let comment = |id: u64, parent: Option<u64>, resolved: Option<bool>| Comment {
        id,
        page: 2,
        parent,
        by: Some(if id == 3 { "nobody" } else { "kim" }.into()),
        at: page_at(id as i64),
        version: version(1),
        doc: json!({"type": "doc", "version": 1, "content": [line(&id.to_string())]}),
        likes: Some(0),
        liked: Some(false),
        about: resolved.map(|resolved| About {
            mark: "m".into(),
            words: "these words".into(),
            resolved,
            by: None,
            at: None,
        }),
    };
    let all = vec![
        comment(1, None, None),
        comment(2, None, Some(true)),
        comment(3, Some(2), None),
        comment(4, Some(99), None),
        comment(5, Some(1), None),
    ];
    let talks = wiki(&mut app, |store| comments_of(store, all).unwrap());
    let shown: Vec<_> = talks
        .iter()
        .map(|it| (&*it.by, it.level, it.resolved, it.about.is_some()))
        .collect();
    let expected = [
        ("Kim", 0, false, false),
        ("Kim", 1, false, false),
        ("Kim", 0, true, true),
        ("Someone", 1, true, false),
        ("Kim", 0, false, false),
    ];
    assert_eq!(shown, expected);
}

/// The menu of several rows and the one of a page lead to the dialog.
#[gpui_kit::test]
fn from_the_menus(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store.set_setting("sync.lists_done", "yes").unwrap();
    });
    go(&mut app, 2);
    with(&mut app, |shell, _, cx| {
        let tree = shell.wiki.tree.clone().unwrap();
        tree.update(cx, |tree, cx| {
            tree.mark(Key::Content(2), cx);
            tree.mark(Key::Content(3), cx);
        });
    });
    app.window(|window, cx| window.right_click("tree-row-3", cx));
    app.settle();
    click_in_menu(&mut app, "Export 2 items…");
    settle(&mut app);
    assert!(has_label(&mut app, "2 pages."));
    press(&mut app, "escape");
    settle(&mut app);
    click_id(&mut app, "page-actions");
    click_in_menu(&mut app, "Export…");
    settle(&mut app);
    assert!(has_label(&mut app, "1 page."));
}

/// Something that is already written goes away again.
#[test]
fn half_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Pages");
    let disk_full = in_new_folder(&path, |folder| {
        fs::write(folder.join("a.html"), "a")?;
        Err(io::ErrorKind::StorageFull.into())
    });
    assert_eq!(
        why_not_written(&disk_full.err().unwrap()),
        "The disk is full."
    );
    let file_is_open_in_word = io::Error::from(io::ErrorKind::PermissionDenied);
    assert!(why_not_written(&file_is_open_in_word).contains("open"));

    let progress = Progress::default();
    let file = dir.path().join("Pages.doc");
    fs::write(&file, "old").unwrap();
    let stopped = write_whole(&file, |out| {
        let mut out = Stops {
            out,
            progress: &progress,
        };
        out.write_all(b"half")?;
        progress.stop.store(true, Relaxed);
        out.write_all(b"the rest")
    });
    assert!(stopped.is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "old");
    assert_eq!(names(dir.path()), ["Pages.doc"]);
}

/// What was there stays when a file can't be written.
#[gpui_kit::test]
fn not_written(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let form = form(&mut app, vec![4]);
    let old = app.dir.path().join("old");
    fs::create_dir(&old).unwrap();
    for (format, as_zip, to) in [
        (Format::Word, true, app.dir.path().join("not there/a.doc")),
        (Format::Html, false, old.clone()),
    ] {
        at(&mut app, &form, |form, window, cx| {
            (form.choice.format, form.choice.as_zip) = (format, as_zip);
            form.write(to, window, cx);
        });
        let why = at(&mut app, &form, |form, _, _| form.problem.clone());
        assert!(why.unwrap().starts_with("The file isn't saved."));
    }
    assert!(names(&old).is_empty() && halves(&app) == 0);
}

#[gpui_kit::test]
fn no_browser(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let form = form(&mut app, vec![4]);
    let why = |form: &mut ExportForm| form.why_not().map(|it| it.to_string());
    let without = at(&mut app, &form, |form, window, cx| {
        form.has_browser = false;
        form.export(window, cx);
        why(form)
    });
    assert!(without.unwrap().starts_with("Install Edge or Chrome"));
    assert!(!app.cx.did_prompt_for_new_path());
    click_id(&mut app, "export-word");
    assert_eq!(at(&mut app, &form, |form, _, _| why(form)), None);
}

#[gpui_kit::test]
fn three_hundred_pages(cx: &mut TestAppContext) {
    let mut app = open(cx);
    for id in 100..400 {
        let page = below(id, 2, &format!("Page {id}"));
        put(&mut app, page, vec![line(&format!("Words {id}"))]);
    }
    let form = form(&mut app, vec![2]);
    click_id(&mut app, "export-below");
    let path = in_folder(&mut app, &form, "All");
    // With "Long page", "Below it" and the list of contents.
    assert_eq!(names(&path).len(), 303);
    assert!(!is_on_screen(&mut app, "export-main"), "nothing to tell");
}
