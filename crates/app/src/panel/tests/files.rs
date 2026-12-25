//! Adding files to a work item, and what someone can do with them.

use std::path::PathBuf;

use gpui_kit::{
    ClipboardEntry, ClipboardItem, ExternalPaths, FileDropEvent, Image, ImageFormat, PlatformInput,
    component::WindowExt, test::TestEventExt,
};
use jirst_core::{
    adf::{Media, media_in},
    ask::FieldKind,
    edits::{Change, Edit, EditState, FileFrom, mark_in},
};

use super::{
    fields::{asks, field, open, show, wait},
    *,
};
use crate::{
    board::tests::type_text,
    edit::tests::{edits, with},
    new_files,
    panel::rich_text::Picture,
};

const PANEL_WIDTH: f32 = 400.;

fn form() -> Vec<FormField> {
    vec![field("description", "Description", FieldKind::LongText)]
}

/// A work item with these files, and a description that someone can change.
fn with_files<'a>(cx: &'a mut TestAppContext, files: Vec<Value>) -> TestApp<'a> {
    open(cx, json!({"attachment": files}), form())
}

/// Makes a file on the disk of someone.
pub(crate) fn on_disk(app: &TestApp, name: &str, bytes: &[u8]) -> PathBuf {
    let folder = app.dir.path().join("theirs");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

pub(crate) fn copy_files(app: &mut TestApp, paths: Vec<PathBuf>) {
    let entry = ClipboardEntry::ExternalPaths(ExternalPaths(paths.into_iter().collect()));
    let entries = vec![entry];
    app.cx.write_to_clipboard(ClipboardItem { entries });
}

fn copy_picture(app: &mut TestApp) {
    let entry = ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, png()));
    let entries = vec![entry];
    app.cx.write_to_clipboard(ClipboardItem { entries });
}

fn send(app: &mut TestApp, event: FileDropEvent) {
    app.window(|window, cx| {
        window.dispatch_event(PlatformInput::FileDrop(event), cx);
    });
    app.settle();
}

/// Holds files over the middle of something.
pub(crate) fn hold(app: &mut TestApp, over: &'static str, paths: &[PathBuf]) -> Point<Pixels> {
    let position = app.window(|window, _| window.find(over).bounds().center());
    let paths = ExternalPaths(paths.iter().cloned().collect());
    send(app, FileDropEvent::Entered { position, paths });
    send(app, FileDropEvent::Pending { position });
    position
}

pub(crate) fn drop_on(app: &mut TestApp, on: &'static str, paths: &[PathBuf]) {
    let position = hold(app, on, paths);
    send(app, FileDropEvent::Submit { position });
    wait(app);
}

/// The files that go to Jira, with the item they are for.
pub(crate) fn added(app: &mut TestApp) -> Vec<(u64, String)> {
    let files = edits(app).into_iter().filter_map(|edit| match edit.change {
        Change::AddFile { name, .. } => Some((edit.item, name)),
        _ => None,
    });
    files.collect()
}

fn names(app: &mut TestApp) -> Vec<String> {
    added(app).into_iter().map(|it| it.1).collect()
}

fn the_file(app: &mut TestApp) -> Edit {
    let is_file = |edit: &Edit| matches!(edit.change, Change::AddFile { .. });
    edits(app).into_iter().find(is_file).unwrap()
}

/// What the row of an attachment says about it.
fn about(app: &mut TestApp, id: &str) -> String {
    let id = format!("attachment-{id}");
    app.window(|window, _| window.find(id).description().unwrap().to_string())
}

fn menu(app: &mut TestApp, id: &str, choose: &str) {
    reveal(app, id.to_string());
    app.click(id.to_string());
    let at = app.window(|window, _| {
        let all = window.find_all_by_role(Role::MenuItem).into_iter();
        let mut all = all.filter(|it| it.label().is_some_and(|it| *it == *choose));
        all.next().unwrap().bounds().center()
    });
    app.window(|window, cx| {
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    wait(app);
}

fn messages(app: &mut TestApp) -> usize {
    app.window(|window, cx| window.notifications(cx).len())
}

fn picture_in(document: &Value) -> Vec<Media> {
    media_in(&adf::read(document))
        .into_iter()
        .cloned()
        .collect()
}

fn own(mut file: Value) -> Value {
    file["author"] = json!({"accountId": "70121:sam"});
    file
}

#[gpui_kit::test]
fn drop_choose_paste(cx: &mut TestAppContext) {
    let mut app = with_files(cx, vec![]);
    let one = on_disk(&app, "one.pdf", b"1");
    let two = on_disk(&app, "two.pdf", b"2");
    drop_on(&mut app, "panel", &[one.clone(), two.clone()]);
    assert_eq!(names(&mut app), ["one.pdf", "two.pdf"]);

    app.click("add-attachment");
    app.cx
        .simulate_path_prompt_response(|_| Some(vec![one.clone()]));
    wait(&mut app);
    assert_eq!(names(&mut app).len(), 3);
    app.click("add-attachment");
    app.cx.simulate_path_prompt_response(|_| None);
    wait(&mut app);
    assert_eq!(names(&mut app).len(), 3);

    copy_files(&mut app, vec![two]);
    press(&mut app, "secondary-v");
    copy_picture(&mut app);
    press(&mut app, "secondary-v");
    wait(&mut app);
    let all = names(&mut app);
    assert!(all.len() == 5 && all[3] == "two.pdf" && all[4].starts_with("image-"));
    // The palette has a text field, and what someone pastes there stays there.
    press(&mut app, "/");
    press(&mut app, "secondary-v");
    press(&mut app, "escape");
    assert_eq!(names(&mut app).len(), 5);

    let folder = one.parent().unwrap().to_path_buf();
    assert_eq!(
        new_files::read(&[folder.clone(), folder.clone()]).1,
        ["Jira doesn't take folders"]
    );
    assert_eq!(messages(&mut app), 0);
    drop_on(&mut app, "panel", &[folder, one]);
    assert_eq!(messages(&mut app), 1);
    // What is not a folder goes.
    assert_eq!(names(&mut app).len(), 6);
    assert!(added(&mut app).iter().all(|it| it.0 == 1));

    // They were copied, so the originals can go.
    let is_kept = |edit: &Edit| matches!(&edit.change, Change::AddFile { from, .. } if matches!(from, FileFrom::Kept(_)));
    assert!(edits(&mut app).iter().all(is_kept));
}

#[gpui_kit::test]
fn where_it_lands(cx: &mut TestAppContext) {
    let mut app = with_files(cx, vec![]);
    let file = on_disk(&app, "one.pdf", b"1");
    let panel_says = "Drop to attach to AB-1";
    let text_says = "Drop to put it in the text";
    // Also while they are over the board.
    hold(&mut app, "card-AB-1", std::slice::from_ref(&file));
    assert!(has(&mut app, panel_says));
    send(&mut app, FileDropEvent::Exited);
    assert!(!has(&mut app, panel_says));

    app.click("add-description");
    wait(&mut app);
    let at = hold(&mut app, "write-description", std::slice::from_ref(&file));
    assert!(has(&mut app, text_says) && !has(&mut app, panel_says));
    let position = point(at.x, at.y + px(400.));
    send(&mut app, FileDropEvent::Pending { position });
    assert!(!has(&mut app, text_says) && has(&mut app, panel_says));
    send(&mut app, FileDropEvent::Submit { position });
    wait(&mut app);
    assert_eq!(names(&mut app), ["one.pdf"]);
    assert!(!has(&mut app, panel_says));

    // Not where nobody can add one.
    store(&mut app, |store| {
        let may = jirst_core::forms::May {
            attach: false,
            ..jirst_core::forms::May::everything()
        };
        store
            .save_space("1", &Vec::new(), &Vec::new(), &may, Utc::now())
            .unwrap();
    });
    news(&mut app, changed(&[1]));
    hold(&mut app, "panel", &[file]);
    assert!(!has(&mut app, panel_says));
    assert!(!is_on_screen(&mut app, "add-attachment"));
}

#[gpui_kit::test]
fn no_files_in_a_text_without_rights(cx: &mut TestAppContext) {
    let mut app = with_files(cx, vec![]);
    let file = on_disk(&app, "boat.png", &png());
    store(&mut app, |store| {
        let may = jirst_core::forms::May {
            attach: false,
            ..jirst_core::forms::May::everything()
        };
        store
            .save_space("1", &Vec::new(), &Vec::new(), &may, Utc::now())
            .unwrap();
    });
    news(&mut app, changed(&[1]));
    app.click("add-description");
    wait(&mut app);
    hold(&mut app, "write-description", std::slice::from_ref(&file));
    assert!(!has(&mut app, "Drop to put it in the text"));
    send(&mut app, FileDropEvent::Exited);
    copy_files(&mut app, vec![file]);
    press(&mut app, "secondary-v");
    assert_eq!(messages(&mut app), 1);
    assert!(!is_on_screen(&mut app, "large-picture") && names(&mut app).is_empty());
}

#[gpui_kit::test]
fn new_file_comes_into_view(cx: &mut TestAppContext) {
    let all = (1..=8).map(|id| file(&id.to_string(), "a.png", "image/png"));
    let mut app = with_files(cx, all.collect());
    app.click("attachments-Images");
    app.click("attachments-look");
    let small = gpui_kit::size(px(1200.), px(420.));
    app.cx.simulate_window_resize(app.handle, small);
    app.settle();
    let path = on_disk(&app, "one.pdf", b"1");
    drop_on(&mut app, "panel", &[path]);
    let row = format!("attachment-edit-{}", the_file(&mut app).id);
    let (row, panel) =
        app.window(|window, _| (window.find(row).bounds(), window.find("panel").bounds()));
    assert!(row.top() >= panel.top() && row.bottom() <= panel.bottom());
}

#[gpui_kit::test]
fn shows_at_once(cx: &mut TestAppContext) {
    let mut app = with_files(cx, vec![]);
    let path = on_disk(&app, "boat.png", &png());
    drop_on(&mut app, "panel", &[path]);
    let edit = the_file(&mut app).id;
    let id = format!("edit-{edit}");
    assert!(has(&mut app, "boat.png"));
    let size = attachments::size_text(png().len() as u64);
    let look = app.window(|_, cx| new_files::picture(&id, cx));
    assert!(matches!(look, Picture::Ready(_)));

    app.sync_says(SyncEvent::Offline);
    assert_eq!(
        about(&mut app, &id),
        format!("{size} · Waiting for a connection")
    );
    app.sync_says(SyncEvent::Synced { at: Utc::now() });
    store(&mut app, |store| {
        let state = EditState::Sending;
        store.set_edit_state(edit, state, false, None).unwrap()
    });
    let percent = 40;
    app.sync_says(SyncEvent::Uploading { edit, percent });
    assert_eq!(about(&mut app, &id), format!("{size} · Uploading 40%"));

    // It opens large, and can be saved before Jira has it.
    app.click(format!("attachment-{id}"));
    wait(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    let folder = with_downloads(&mut app);
    app.click(format!("download-{id}"));
    wait(&mut app);
    assert_eq!(names_in(&folder), ["boat.png"]);
}

#[gpui_kit::test]
fn odd_names(cx: &mut TestAppContext) {
    let mut app = with_files(cx, vec![]);
    let name = if cfg!(windows) {
        "naam é, 日本;x.png"
    } else {
        "a:b?é, 日本;x.png"
    };
    let path = on_disk(&app, name, &png());
    drop_on(&mut app, "panel", &[path]);
    let expected = if cfg!(windows) {
        name
    } else {
        "a_b_é, 日本;x.png"
    };
    assert_eq!(names(&mut app), [expected]);
    let before = Local::now().naive_local() - TimeDelta::seconds(1);
    copy_picture(&mut app);
    press(&mut app, "secondary-v");
    let name = names(&mut app).remove(1);
    let at = chrono::NaiveDateTime::parse_from_str(&name, "image-%Y%m%d-%H%M%S.png").unwrap();
    assert!(at >= before && at <= Local::now().naive_local(), "{name}");
}

#[gpui_kit::test]
fn picture_in_a_text(cx: &mut TestAppContext) {
    let mut app = with_files(cx, vec![]);
    let written = |app: &mut TestApp| {
        let panel = panel(app);
        app.cx.read(|cx| panel.read(cx).description_document(cx))
    };
    app.click("add-description");
    wait(&mut app);
    type_text(&mut app, "Look");
    copy_picture(&mut app);
    press(&mut app, "secondary-v");
    wait(&mut app);
    let first = picture_in(&written(&mut app).unwrap());
    let size = imagesize::blob_size(&png()).unwrap();
    let [media] = &first[..] else {
        panic!("{} pictures", first.len())
    };
    assert_eq!(media.width, Some(size.width as f32));
    let id = media.media_id.clone().unwrap();
    assert!(mark_in(&id).is_some());
    let look = app.window(|_, cx| new_files::picture(&id, cx));
    assert!(matches!(look, Picture::Ready(_)));
    let label = media.name.clone().unwrap();
    assert!(find(&mut app, &label).bounds().size.width < px(PANEL_WIDTH));

    // Another file is one with its name.
    let pdf = on_disk(&app, "offer.pdf", b"1");
    drop_on(&mut app, "write-description", &[pdf]);
    assert_eq!(picture_in(&written(&mut app).unwrap()).len(), 2);
    // Nothing goes to Jira before it is saved.
    assert!(edits(&mut app).is_empty());

    app.restart();
    asks(&mut app, Some(Ok(form())));
    show(&mut app);
    app.click("keep-editing");
    wait(&mut app);
    assert_eq!(picture_in(&written(&mut app).unwrap()).len(), 2);
    let look = app.window(|_, cx| new_files::picture(&id, cx));
    assert!(matches!(look, Picture::Ready(_) | Picture::Loading));

    app.click("save-description");
    wait(&mut app);
    assert_eq!(names(&mut app).len(), 2);
    // The text shows it while it is on its way.
    assert!(has(&mut app, &label));
    // And a press on it shows it large.
    let content = panel(&mut app);
    app.window(|window, cx| {
        content.update(cx, |panel, cx| {
            let media = panel.content().unwrap().item.fields["description"].clone();
            let all = picture_in(&media).into_iter();
            let mut all = all.filter(|it| it.name.as_ref() == Some(&label));
            let media = all.next().unwrap();
            panel.open_media(&media, window, cx);
        });
    });
    wait(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
}

#[gpui_kit::test]
fn picture_from_another_work_item(cx: &mut TestAppContext) {
    let text = doc(json!([
        media("m-1", Some("boat.png")),
        media("m-2", Some("gone.png"))
    ]));
    let files = json!([file("7", "boat.png", "image/png")]);
    let fields = json!({"description": text, "attachment": files});
    let mut app = open(cx, fields, form());
    store(&mut app, |store| {
        store.save_work_items(&[item(2, TO_DO, json!({}))]).unwrap()
    });
    news(&mut app, changed(&[1, 2]));
    app.click("change-description");
    wait(&mut app);
    press(&mut app, "secondary-a");
    press(&mut app, "secondary-c");
    press(&mut app, "escape");
    app.click("card-AB-2");
    app.wait(REST);
    app.click("add-description");
    wait(&mut app);
    press(&mut app, "secondary-v");
    wait(&mut app);
    app.click("save-description");
    wait(&mut app);
    assert_eq!(added(&mut app), [(2, "boat.png".to_string())]);
    let is_text = |edit: &Edit| matches!(&edit.change, Change::Field { to, .. } if adf::plain(to).contains("gone.png"));
    assert!(edits(&mut app).iter().any(is_text));
    match the_file(&mut app).change {
        Change::AddFile { from, .. } => {
            assert!(
                from == FileFrom::Jira {
                    attachment: "7".into()
                }
            );
        }
        _ => unreachable!(),
    }
}

#[gpui_kit::test]
fn delete(cx: &mut TestAppContext) {
    let files = vec![
        own(file("1", "invoice.pdf", "application/pdf")),
        file("2", "theirs.pdf", "application/pdf"),
        own(file("3", "boat.png", "image/png")),
    ];
    let mut app = with_files(cx, files.clone());
    // Until sync knows, only what is someone's own.
    app.click("more-2");
    assert!(has(&mut app, "Download") && !has(&mut app, "Delete"));
    press(&mut app, "escape");
    menu(&mut app, "more-1", "Delete");
    assert!(has(&mut app, "Delete invoice.pdf?"));
    app.click("cancel");
    wait(&mut app);
    assert!(edits(&mut app).is_empty());
    menu(&mut app, "more-1", "Delete");
    app.click("ok");
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "attachment-1"));
    assert!(matches!(&edits(&mut app)[0].change, Change::RemoveFile { id, .. } if id == "1"));

    let text = doc(json!([media("m-1", Some("boat.png"))]));
    let mut newer = item(1, TO_DO, json!({"attachment": files, "description": text}));
    newer.updated = Utc::now() + TimeDelta::seconds(5);
    store(&mut app, |store| {
        store.save_work_items(&[newer]).unwrap();
        let may = jirst_core::forms::May::everything();
        store
            .save_space("1", &Vec::new(), &Vec::new(), &may, Utc::now())
            .unwrap();
    });
    news(&mut app, changed(&[1]));
    menu(&mut app, "more-3", "Delete");
    let warning = "It is used in the description, and goes from there too.";
    assert!(app.window(|window, _| {
        let said = |it: Option<&str>| it.is_some_and(|it| it.contains(warning));
        let all = window.elements();
        all.iter()
            .any(|it| said(it.label()) || said(it.description()))
    }));
    app.click("cancel");
    wait(&mut app);
    menu(&mut app, "more-2", "Delete");
    app.click("ok");
    wait(&mut app);
    assert!(!is_on_screen(&mut app, "attachment-2"));

    // One that is still on its way just doesn't go.
    let path = on_disk(&app, "new.pdf", b"1");
    drop_on(&mut app, "panel", &[path]);
    let id = the_file(&mut app).id;
    menu(&mut app, &format!("more-edit-{id}"), "Delete");
    app.click("ok");
    wait(&mut app);
    assert!(names(&mut app).is_empty());
}

#[gpui_kit::test]
fn list_and_grid(cx: &mut TestAppContext) {
    let mut all = vec![
        file("1", "a.png", "image/png"),
        file("2", "b.pdf", "application/pdf"),
        file("3", "c.mp4", "video/mp4"),
        file("4", "d.png", "image/png"),
        file("5", "e.zip", "application/zip"),
    ];
    let mut app = with_files(cx, all.clone());
    assert!(!is_on_screen(&mut app, "attachments-All"));
    all.push(file("6", "f.png", "image/png"));
    let mut newer = item(1, TO_DO, json!({"attachment": all}));
    newer.updated = Utc::now() + TimeDelta::seconds(5);
    store(&mut app, |store| store.save_work_items(&[newer]).unwrap());
    news(&mut app, changed(&[1]));
    let shown = |app: &mut TestApp| -> Vec<u32> {
        let ids = 1..=6;
        ids.filter(|id| is_on_screen(app, format!("attachment-{id}")))
            .collect()
    };
    assert_eq!(shown(&mut app).len(), 6);
    let top = |app: &mut TestApp, id: u32| {
        app.window(|window, _| window.find(format!("attachment-{id}")).bounds().top())
    };
    assert_ne!(top(&mut app, 1), top(&mut app, 2));
    for (filter, left) in [
        ("Documents", vec![2, 5]),
        ("Videos", vec![3]),
        ("Images", vec![1, 4, 6]),
    ] {
        app.click(format!("attachments-{filter}"));
        assert_eq!(shown(&mut app), left, "{filter}");
    }
    app.click("attachments-look");
    assert_eq!(top(&mut app, 1), top(&mut app, 4));
    app.restart();
    show(&mut app);
    assert_eq!(shown(&mut app), [1, 4, 6]);
    assert_eq!(top(&mut app, 1), top(&mut app, 4));
    // A work item with few files shows all of them.
    let mut newer = item(
        1,
        TO_DO,
        json!({"attachment": [file("2", "b.pdf", "application/pdf")]}),
    );
    newer.updated = Utc::now() + TimeDelta::seconds(9);
    store(&mut app, |store| store.save_work_items(&[newer]).unwrap());
    news(&mut app, changed(&[1]));
    assert_eq!(shown(&mut app), [2]);
}

#[gpui_kit::test]
fn more_actions(cx: &mut TestAppContext) {
    let mut app = with_files(cx, vec![own(file("1", "a b#.pdf", "application/pdf"))]);
    let fake = jira(&mut app);
    fake.files.lock().unwrap().insert("1".into(), png());
    let folder = with_downloads(&mut app);
    menu(&mut app, "more-1", "Download");
    assert_eq!(names_in(&folder), ["a b#.pdf"]);
    menu(&mut app, "more-1", "Copy link");
    let copied = app.cx.read_from_clipboard().unwrap().text().unwrap();
    assert_eq!(
        copied,
        "https://example.atlassian.net/secure/attachment/1/a%20b%23.pdf"
    );
    menu(&mut app, "more-1", "Rename in browser");
    assert_eq!(
        app.cx.opened_url().as_deref(),
        Some("https://example.atlassian.net/browse/AB-1")
    );
}

#[gpui_kit::test]
fn download_all(cx: &mut TestAppContext) {
    let files = vec![
        file("1", "name.pdf", "application/pdf"),
        file("2", "name.pdf", "application/pdf"),
        file("3", "gone.pdf", "application/pdf"),
    ];
    let mut app = with_files(cx, files);
    let fake = jira(&mut app);
    for id in ["1", "2"] {
        fake.files.lock().unwrap().insert(id.into(), png());
    }
    let folder = with_downloads(&mut app);
    menu(&mut app, "attachments-more", "Download all");
    assert_eq!(names_in(&folder), ["AB-1"]);
    let first = folder.join("AB-1");
    assert_eq!(names_in(&first), ["name (1).pdf", "name.pdf"]);
    assert_eq!(app.cx.opened_path().unwrap(), first);
    assert!(has(
        &mut app,
        "Can't download gone.pdf: This file needs a connection. The rest is in AB-1"
    ));

    fake.files.lock().unwrap().insert("3".into(), png());
    menu(&mut app, "attachments-more", "Download all");
    assert_eq!(names_in(&folder.join("AB-1 (1)")).len(), 3);
    assert!(has(&mut app, "Saved in AB-1 (1)"));

    // Before anything in the background goes on.
    let panel = panel(&mut app);
    panel.update(app.cx, |panel, cx| panel.download_all(cx));
    assert!(has(&mut app, "Downloading 1 of 3"));
    app.window(|window, cx| window.click("stop-all", cx));
    app.settle();
    assert!(has(&mut app, "Stopped"));
    wait(&mut app);
    assert_eq!(names_in(&folder), ["AB-1", "AB-1 (1)"]);
    with(&mut app, |_, _, _| ());
    assert!(!has(&mut app, "Downloading 1 of 3"));
}
