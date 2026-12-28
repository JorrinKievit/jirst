//! Pictures and files in a page: which file it is, getting it, and what a press does.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui_kit::{
    TestAppContext,
    component::WindowExt,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use jirst_core::{
    files::Files,
    wiki::{
        Asked, FileOf, Kind, Life, WikiEvent, calls::files::FileVersion, files::name_of, find::Of,
    },
};
use serde_json::{Value, json};

use super::{
    links::How,
    media::{AskFiles, FileLabels},
    page_tests::{
        click_id, content, go, line, long, on_page, open, says, scroll_to, settle, text, top,
        version, wiki, with,
    },
};
use crate::{
    board::tests::{click_label, has_label, is_on_screen, press, type_text},
    testing::TestApp,
};

#[derive(Default)]
pub(super) struct Fake {
    /// By the id of the file.
    bytes: Mutex<HashMap<String, Vec<u8>>>,
    list: Mutex<Option<Vec<FileOf>>>,
    trouble: Mutex<Option<Asked>>,
    asked: Mutex<Vec<String>>,
    /// To Confluence they aren't there as a page.
    blogs: Mutex<Vec<u64>>,
    /// Happens while a file is on its way.
    meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// By the id of the file.
    pub versions: Mutex<HashMap<String, Vec<FileVersion>>>,
    pub labels: Mutex<FileLabels>,
    /// How often someone asked for those.
    pub label_asks: Mutex<usize>,
}

impl Fake {
    pub fn asked(&self) -> Vec<String> {
        let mut asked = std::mem::take(&mut *self.asked.lock().unwrap());
        asked.sort();
        asked
    }

    pub fn fails(&self, why: Option<Asked>) {
        *self.trouble.lock().unwrap() = why;
    }

    pub fn has(&self, id: &str, bytes: Vec<u8>) {
        self.bytes.lock().unwrap().insert(id.into(), bytes);
    }
}

impl AskFiles for Fake {
    fn list(&self, kind: Kind, page: u64) -> Result<Vec<FileOf>, Asked> {
        if (kind == Kind::Blog) != self.blogs.lock().unwrap().contains(&page) {
            return Err(Asked::Gone);
        }
        self.asked.lock().unwrap().push(format!("list {page}"));
        match self.trouble.lock().unwrap().clone() {
            Some(why) => Err(why),
            None => Ok(self.list.lock().unwrap().clone().unwrap_or_default()),
        }
    }

    fn bytes(&self, file: &FileOf, _: Life, is_preview: bool) -> Result<Vec<u8>, Asked> {
        let (id, version) = (&file.id, file.version.number);
        let what = if is_preview { " preview" } else { "" };
        let line = format!("{id} {version}{what}");
        self.asked.lock().unwrap().push(line);
        if let Some(why) = self.trouble.lock().unwrap().clone() {
            return Err(why);
        }
        if let Some(meanwhile) = self.meanwhile.lock().unwrap().take() {
            meanwhile();
        }
        let bytes = self.bytes.lock().unwrap().get(id).cloned();
        bytes.ok_or(Asked::Gone)
    }

    fn versions(&self, file: &str) -> Result<Vec<FileVersion>, Asked> {
        let all = self.versions.lock().unwrap().get(file).cloned();
        all.ok_or(Asked::Offline)
    }

    fn labels(&self, _: Result<u64, &str>) -> Result<FileLabels, Asked> {
        *self.label_asks.lock().unwrap() += 1;
        match self.trouble.lock().unwrap().clone() {
            Some(why) => Err(why),
            None => Ok(self.labels.lock().unwrap().clone()),
        }
    }
}

pub(super) fn png() -> Vec<u8> {
    include_bytes!("../../assets/sample.png").to_vec()
}

/// As far as its first bytes tell.
pub(super) fn png_of(width: u32, height: u32) -> Vec<u8> {
    let mut png = png();
    png[16..20].copy_from_slice(&width.to_be_bytes());
    png[20..24].copy_from_slice(&height.to_be_bytes());
    png
}

pub(super) fn file(number: u64, name: &str, kind: &str) -> FileOf {
    FileOf {
        id: format!("att{number}"),
        page: 5,
        name: name.into(),
        kind: kind.into(),
        media: format!("m{number}"),
        version: version(1),
        about: Default::default(),
    }
}

/// As Confluence gives it back.
pub(super) fn media(number: u64, name: &str) -> Value {
    json!({"type": "media", "attrs": {"type": "file", "id": format!("m{number}"),
        "collection": "contentId-5", "width": 400, "height": 300, "__fileName": name,
        "__fileSize": 48_000}})
}

pub(super) fn single(media: Value) -> Value {
    json!({"type": "mediaSingle", "attrs": {"layout": "center", "width": 200, "widthType": "pixel"},
        "content": [media]})
}

fn inline(number: u64, name: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "mediaInline", "attrs": {
        "id": format!("m{number}"), "collection": "contentId-5", "__fileName": name}}]})
}

/// Page 5 on the screen, with this text and these files.
fn with_files<'a>(
    cx: &'a mut TestAppContext,
    files: Vec<FileOf>,
    blocks: Vec<Value>,
) -> (TestApp<'a>, Arc<Fake>) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store.put_content(&[content(5, "Slate")]).unwrap();
        store.put_files(&files).unwrap();
    });
    let fake = Arc::new(Fake::default());
    for file in &files {
        fake.has(&file.id, png());
    }
    go(&mut app, 5);
    let ask = fake.clone();
    on_page(&mut app, |page, cx| {
        page.media.update(cx, |media, _| media.ask = Some(ask));
    });
    wiki(&mut app, |store| {
        store.put_text(5, &text("Slate", blocks, 1)).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    (app, fake)
}

fn with_downloads(app: &mut TestApp) -> PathBuf {
    let folder = app.dir.path().join("Downloads");
    std::fs::create_dir_all(&folder).unwrap();
    let there = folder.clone();
    on_page(app, |page, cx| {
        page.media
            .update(cx, |media, _| media.downloads = Some(there));
    });
    folder
}

pub(super) fn names_in(folder: &PathBuf) -> Vec<String> {
    let files = std::fs::read_dir(folder).unwrap();
    let names = files.map(|it| it.unwrap().file_name().into_string().unwrap());
    names.collect()
}

fn notes(app: &mut TestApp) -> usize {
    app.window(|window, cx| window.notifications(cx).len())
}

fn is_kept(app: &mut TestApp, file: &FileOf) -> bool {
    let shell = app.shell();
    let session = app.cx.read(|cx| shell.read(cx).session().clone());
    let mut files = Files::open(&session).unwrap();
    files.get(&name_of(file), false).unwrap().is_some()
}

#[gpui_kit::test]
fn shows_and_opens_large(cx: &mut TestAppContext) {
    let files = vec![
        file(1, "a.png", "image/png"),
        file(2, "b.png", "image/png"),
        file(3, "c.pdf", "application/pdf"),
    ];
    // The first one is in the text twice.
    let blocks = vec![
        single(media(1, "a.png")),
        single(media(2, "b.png")),
        json!({"type": "mediaGroup", "content": [media(3, "c.pdf"), media(1, "a.png")]}),
    ];
    let (mut app, fake) = with_files(cx, files, blocks);
    // Each once, and nothing for a file that nobody asked for.
    assert_eq!(fake.asked(), ["att1 1", "att2 1"]);
    assert!(!has_label(&mut app, "b.png, loading"));
    click_label(&mut app, "b.png");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    assert!(has_label(&mut app, "2 of 2"));
    press(&mut app, "left");
    assert!(has_label(&mut app, "1 of 2"));
    press(&mut app, "escape");
    app.wait(Duration::from_secs(1));
    // From this computer the next time, also without a connection.
    fake.fails(Some(Asked::Offline));
    go(&mut app, 2);
    go(&mut app, 5);
    settle(&mut app);
    assert!(!has_label(&mut app, "b.png, loading"));
    assert!(has_label(&mut app, "b.png"));
}

/// Confluence can call anything a picture.
#[gpui_kit::test]
fn false_type(cx: &mut TestAppContext) {
    let files = vec![file(1, "invoice.exe", "image/png")];
    let (mut app, fake) = with_files(cx, files, vec![single(media(1, "invoice.exe"))]);
    let folder = with_downloads(&mut app);
    fake.has("att1", b"MZ".to_vec());
    on_page(&mut app, |page, cx| {
        page.media.update(cx, |media, cx| media.clear(cx));
    });
    wiki(&mut app, |store| {
        store.put_files(&[newer(1, "invoice.exe")]).unwrap()
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    click_label(&mut app, "Open: invoice.exe");
    settle(&mut app);
    app.click("open-large");
    settle(&mut app);
    assert_eq!(app.cx.opened_path(), None);
    assert_eq!(names_in(&folder), ["invoice.exe"]);
}

/// The second version of a file, which has another id for a text.
fn newer(number: u64, name: &str) -> FileOf {
    FileOf {
        version: version(2),
        media: format!("m{number}-second"),
        ..file(number, name, "image/png")
    }
}

#[gpui_kit::test]
fn new_version_of_a_file(cx: &mut TestAppContext) {
    let files = vec![file(1, "a.png", "image/png")];
    let (mut app, fake) = with_files(cx, files, vec![single(media(1, "a.png"))]);
    assert_eq!(fake.asked(), ["att1 1"]);
    // The text on this computer still has the old id then.
    wiki(&mut app, |store| {
        store.put_files(&[newer(1, "a.png")]).unwrap()
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert_eq!(fake.asked(), ["att1 2"]);
    assert!(has_label(&mut app, "a.png"));
}

/// Confluence was asked for the files of the page before, and what it said then is old.
#[gpui_kit::test]
fn list_from_before(cx: &mut TestAppContext) {
    let old = file(1, "a.png", "image/png");
    let blocks = vec![single(media(1, "a.png")), single(media(8, "late.png"))];
    let (mut app, fake) = with_files(cx, vec![old.clone()], vec![line("Nothing yet")]);
    *fake.list.lock().unwrap() = Some(vec![old]);
    wiki(&mut app, |store| {
        store.put_text(5, &text("Slate", blocks, 2)).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert_eq!(fake.asked(), ["att1 1", "list 5"]);
    *fake.list.lock().unwrap() = Some(vec![newer(1, "a.png")]);
    wiki(&mut app, |store| {
        store.put_files(&[newer(1, "a.png")]).unwrap()
    });
    says(&mut app, WikiEvent::Changed(vec![5, 9]));
    settle(&mut app);
    assert_eq!(fake.asked(), ["att1 2", "list 5"]);
    // And then it is deleted.
    *fake.list.lock().unwrap() = Some(vec![]);
    wiki(&mut app, |store| {
        store.remove_files(&["att1".into()]).unwrap()
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert!(says_words(&mut app, "This file is gone: a.png"));
}

#[gpui_kit::test]
fn not_there(cx: &mut TestAppContext) {
    let deleted = json!({"type": "media", "attrs": {"type": "file", "id": "UNKNOWN_MEDIA_ID",
        "collection": "", "alt": "lost.png", "width": 400, "height": 300}});
    let blocks = vec![single(deleted), single(media(8, "late.png"))];
    let (mut app, fake) = with_files(cx, vec![], blocks);
    // One that the copy doesn't have can be there, so Confluence has to say it.
    assert_eq!(fake.asked(), ["list 5"]);
    assert!(says_words(&mut app, "This file is gone: lost.png"));
    assert!(says_words(&mut app, "This file is gone: late.png"));
    // It came in after all.
    *fake.list.lock().unwrap() = Some(vec![]);
    fake.has("att8", png());
    wiki(&mut app, |store| {
        store
            .put_files(&[file(8, "late.png", "image/png")])
            .unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert!(has_label(&mut app, "late.png"));
    assert_eq!(fake.asked(), ["att8 1"]);
}

/// Whether a picture has this in its place.
fn says_words(app: &mut TestApp, words: &str) -> bool {
    on_page(app, |page, cx| {
        let blocks = page.reader.read(cx).blocks().clone();
        let known = page.media.read(cx).known.clone();
        jirst_core::adf::media_in(&blocks).into_iter().any(|media| {
            let picture = known.borrow_mut().look(media);
            matches!(picture, crate::panel::rich_text::Picture::Missing(why) if *why == *words)
        })
    })
}

#[gpui_kit::test]
fn without_a_connection(cx: &mut TestAppContext) {
    let files = vec![
        file(1, "a.png", "image/png"),
        file(3, "c.pdf", "application/pdf"),
    ];
    let blocks = vec![
        single(media(1, "a.png")),
        inline(3, "c.pdf"),
        single(media(8, "x.png")),
    ];
    let mut app = open(cx);
    // Before the page asks anything.
    let fake = {
        wiki(&mut app, |store| {
            store.put_content(&[content(5, "Slate")]).unwrap();
            store.put_files(&files).unwrap();
            store.put_text(5, &text("Slate", blocks, 1)).unwrap();
        });
        Arc::new(Fake::default())
    };
    go(&mut app, 5);
    settle(&mut app);
    assert!(says_words(&mut app, "This picture needs a connection"));
    // Unknown isn't gone.
    assert!(says_words(&mut app, "This file needs a connection"));
    let before = notes(&mut app);
    click_label(&mut app, "c.pdf");
    settle(&mut app);
    assert_eq!((notes(&mut app), app.cx.opened_path()), (before + 1, None));
    // It is back, which sync says about the open page.
    fake.has("att1", png());
    fake.has("att3", b"%PDF".to_vec());
    let ask = fake.clone();
    on_page(&mut app, |page, cx| {
        page.media.update(cx, |media, _| media.ask = Some(ask));
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert_eq!(fake.asked(), ["att1 1", "list 5"]);
    assert!(says_words(&mut app, "This file is gone: x.png"));
    // It slides in.
    app.wait(Duration::from_secs(1));
    app.click("file-next");
    app.wait(Duration::from_secs(1));
    let path = app.cx.opened_path().unwrap();
    assert_eq!(path.file_name().unwrap(), "c.pdf");
    assert_eq!(notes(&mut app), before);
}

#[gpui_kit::test]
fn slow_down_comes_back(cx: &mut TestAppContext) {
    let name = |it: u64| format!("{it}.png");
    let files: Vec<_> = (1..=6).map(|it| file(it, &name(it), "image/png")).collect();
    let (mut app, fake) = with_files(cx, files, vec![line("Nothing yet")]);
    let wait = Duration::from_secs(20);
    fake.fails(Some(Asked::SlowDown { wait }));
    let small = |it: u64| {
        let mut media = media(it, &name(it));
        media["attrs"]["width"] = json!(60);
        media["attrs"]["height"] = json!(40);
        json!({"type": "mediaSingle", "attrs": {"layout": "center"}, "content": [media]})
    };
    wiki(&mut app, |store| {
        let blocks = (1..=6).map(small).collect();
        store.put_text(5, &text("Slate", blocks, 2)).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    // Those that were on their way, and none after that.
    assert_eq!(fake.asked().len(), 4);
    fake.fails(None);
    app.wait(wait);
    settle(&mut app);
    assert_eq!(fake.asked().len(), 6);
    assert!(has_label(&mut app, "6.png"));
}

/// A program is only saved, and the message about that goes by itself.
#[gpui_kit::test]
fn program_in_a_line(cx: &mut TestAppContext) {
    let files = vec![file(1, "tool.exe", "application/octet-stream")];
    let (mut app, _) = with_files(cx, files, vec![inline(1, "tool.exe")]);
    let folder = with_downloads(&mut app);
    let before = notes(&mut app);
    click_label(&mut app, "tool.exe");
    settle(&mut app);
    assert_eq!(app.cx.opened_path(), None);
    assert_eq!(names_in(&folder), ["tool.exe"]);
    assert_eq!(notes(&mut app), before + 1);
    app.wait(Duration::from_secs(10));
    assert_eq!(notes(&mut app), before);
}

/// A film shows a frame, and another program plays it.
#[gpui_kit::test]
fn film(cx: &mut TestAppContext) {
    let files = vec![file(1, "tour.mp4", "video/mp4")];
    let (mut app, fake) = with_files(cx, files, vec![single(media(1, "tour.mp4"))]);
    assert_eq!(fake.asked(), ["att1 1 preview"]);
    click_label(&mut app, "Play tour.mp4");
    settle(&mut app);
    assert_eq!(fake.asked(), ["att1 1"]);
    let path = app.cx.opened_path().unwrap();
    assert_eq!(path.file_name().unwrap(), "tour.mp4");
}

#[gpui_kit::test]
fn huge_picture(cx: &mut TestAppContext) {
    let files = vec![file(1, "a.png", "image/png")];
    let mut app = open(cx);
    let huge = png_of(12_000, 9_000);
    let fake = Arc::new(Fake::default());
    fake.has("att1", huge.clone());
    wiki(&mut app, |store| {
        store.put_content(&[content(5, "Slate")]).unwrap();
        store.put_files(&files).unwrap();
    });
    go(&mut app, 5);
    let ask = fake.clone();
    on_page(&mut app, |page, cx| {
        page.media.update(cx, |media, _| media.ask = Some(ask));
    });
    wiki(&mut app, |store| {
        let blocks = vec![single(media(1, "a.png"))];
        store.put_text(5, &text("Slate", blocks, 1)).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    // It isn't decoded, and another program can.
    click_label(&mut app, "Open: a.png");
    settle(&mut app);
    let path = app.cx.opened_path().unwrap();
    assert_eq!(std::fs::read(path).unwrap(), huge);
}

#[gpui_kit::test]
fn no_jump(cx: &mut TestAppContext) {
    let files = (1..=30).map(|it| file(it, &format!("{it}.png"), "image/png"));
    let files: Vec<_> = files.collect();
    let pictures = (1..=30).map(|it| single(media(it, &format!("{it}.png"))));
    let blocks: Vec<_> = pictures.chain(long(40)).collect();
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store.put_content(&[content(5, "Slate")]).unwrap();
        store.put_files(&files).unwrap();
        store.put_text(5, &text("Slate", blocks, 1)).unwrap();
    });
    go(&mut app, 5);
    // Every one has been on the screen without its picture.
    for block in (0..30).step_by(3) {
        scroll_to(&mut app, block);
    }
    scroll_to(&mut app, 32);
    assert_eq!(top(&mut app), "Line 2");
    let place = |app: &mut TestApp| on_page(app, |page, cx| page.place(cx).offset_in_item);
    let before = place(&mut app);
    let fake = Arc::new(Fake::default());
    files.iter().for_each(|it| fake.has(&it.id, png()));
    let ask = fake.clone();
    on_page(&mut app, |page, cx| {
        page.media.update(cx, |media, _| media.ask = Some(ask));
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert_eq!(
        (top(&mut app).as_str(), place(&mut app)),
        ("Line 2", before)
    );
    scroll_to(&mut app, 29);
    assert!(has_label(&mut app, "30.png"));
    assert!(fake.asked().contains(&"att30 1".to_string()));
}

#[gpui_kit::test]
fn picture_of_a_restricted_page(cx: &mut TestAppContext) {
    let files = vec![file(1, "a.png", "image/png")];
    let (mut app, _) = with_files(cx, files.clone(), vec![single(media(1, "a.png"))]);
    assert!(is_kept(&mut app, &files[0]));
    click_label(&mut app, "a.png");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    wiki(&mut app, |store| store.remove(&[5]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![5]));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "large-picture"));
    assert!(has_label(&mut app, "This page is gone"));
    assert!(!is_kept(&mut app, &files[0]));
}

fn back_online(app: &mut TestApp, fake: &Fake) {
    fake.fails(None);
    says(app, WikiEvent::Changed(vec![5]));
    settle(app);
}

#[gpui_kit::test]
fn viewer_goes_on(cx: &mut TestAppContext) {
    let name = |it: u64| format!("{it}.png");
    let files: Vec<_> = (1..=30)
        .map(|it| file(it, &name(it), "image/png"))
        .collect();
    let blocks = (1..=30).map(|it| single(media(it, &name(it))));
    let (mut app, fake) = with_files(cx, files, blocks.collect());
    click_label(&mut app, "1.png");
    settle(&mut app);
    fake.fails(Some(Asked::Offline));
    // Far below what the page has in view.
    for _ in 0..20 {
        press(&mut app, "right");
    }
    settle(&mut app);
    assert!(has_label(&mut app, "21 of 30"));
    assert!(!is_on_screen(&mut app, "large-picture"));
    assert!(has_label(&mut app, "This picture needs a connection"));
    back_online(&mut app, &fake);
    assert!(is_on_screen(&mut app, "large-picture"));
    // The one on the screen and one that isn't here yet get a new version.
    fake.asked();
    let new = [newer(21, "21.png"), newer(28, "28.png")];
    wiki(&mut app, |store| store.put_files(&new).unwrap());
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    assert_eq!(fake.asked(), ["att21 2"]);
    for _ in 0..7 {
        press(&mut app, "right");
    }
    settle(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    assert!(fake.asked().contains(&"att28 2".to_string()));
    let folder = with_downloads(&mut app);
    app.click("save-picture");
    settle(&mut app);
    assert_eq!(names_in(&folder), ["28.png"]);
    // Someone deletes it.
    wiki(&mut app, |store| {
        store.remove_files(&["att28".into()]).unwrap()
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert!(has_label(&mut app, "This file is gone: 28.png"));
}

#[gpui_kit::test]
fn file_of_another_page(cx: &mut TestAppContext) {
    let other = FileOf {
        page: 9,
        ..file(1, "a.png", "image/png")
    };
    let mut there = media(1, "a.png");
    there["attrs"]["collection"] = json!("contentId-9");
    let (mut app, fake) = with_files(cx, vec![], vec![line("Nothing yet")]);
    // The copy doesn't have page 9 yet, and Confluence does.
    fake.has("att1", png());
    *fake.list.lock().unwrap() = Some(vec![other.clone()]);
    wiki(&mut app, |store| {
        store
            .put_text(5, &text("Slate", vec![single(there)], 2))
            .unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert_eq!(fake.asked(), ["att1 1", "list 9"]);
    click_label(&mut app, "a.png");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    assert!(!is_kept(&mut app, &other));
    // It comes with a newer file, and then this person may not see it any more.
    wiki(&mut app, |store| {
        store.put_content(&[content(9, "Other")]).unwrap();
        let new = FileOf {
            page: 9,
            ..newer(1, "a.png")
        };
        store.put_files(&[new]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![9]));
    settle(&mut app);
    assert_eq!(fake.asked(), ["att1 2"]);
    assert!(is_on_screen(&mut app, "large-picture"));
    wiki(&mut app, |store| store.remove(&[9]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![9]));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "large-picture"));
    assert!(says_words(&mut app, "This file is gone: a.png"));
}

#[gpui_kit::test]
fn room_for_two_large_ones(cx: &mut TestAppContext) {
    let files = vec![file(1, "a.png", "image/png"), file(2, "b.png", "image/png")];
    let blocks = vec![single(media(1, "a.png")), single(media(2, "b.png"))];
    let (mut app, _) = with_files(cx, files, blocks);
    assert!(are_drawn(&mut app));
}

/// Whether the last frame had every picture of the page.
fn are_drawn(app: &mut TestApp) -> bool {
    on_page(app, |page, cx| {
        let blocks = page.reader.read(cx).blocks().clone();
        let mut known = page.media.read(cx).known.borrow_mut();
        // As if nothing fits.
        known.make_room(1);
        let all = jirst_core::adf::media_in(&blocks);
        let is_ready = |it| matches!(known.look(it), crate::panel::rich_text::Picture::Ready(_));
        all.into_iter().all(is_ready)
    })
}

/// The editor and its preview draw them in the same way as the page.
#[gpui_kit::test]
fn pictures_while_editing(cx: &mut TestAppContext) {
    let files = vec![file(1, "a.png", "image/png")];
    let blocks = vec![line("Above"), single(media(1, "a.png")), line("Below")];
    let (mut app, _) = with_files(cx, files, blocks);
    let some_frames = |app: &mut TestApp| {
        for _ in 0..4 {
            on_page(app, |_, cx| cx.notify());
            settle(app);
        }
    };
    press(&mut app, "e");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "edit-page"));
    some_frames(&mut app);
    assert!(are_drawn(&mut app));
    click_id(&mut app, "preview");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "preview-title"));
    some_frames(&mut app);
    assert!(are_drawn(&mut app));
}

/// A press on a file that Confluence is still asked about opens it when the answer comes, unless
/// it isn't there.
#[gpui_kit::test]
fn press_before_it_is_known(cx: &mut TestAppContext) {
    let (mut app, fake) = with_files(cx, vec![], vec![inline(3, "c.pdf")]);
    fake.has("att3", b"%PDF".to_vec());
    *fake.list.lock().unwrap() = Some(vec![file(3, "c.pdf", "application/pdf")]);
    click_label(&mut app, "c.pdf");
    settle(&mut app);
    let path = app.cx.opened_path().unwrap();
    assert_eq!(path.file_name().unwrap(), "c.pdf");
}

#[gpui_kit::test]
fn went_on_before_it_is_known(cx: &mut TestAppContext) {
    let (mut app, fake) = with_files(cx, vec![], vec![inline(3, "c.pdf")]);
    fake.has("att3", b"%PDF".to_vec());
    *fake.list.lock().unwrap() = Some(vec![file(3, "c.pdf", "application/pdf")]);
    // Nothing in the background runs before `settle`, so there is no answer yet.
    app.window(|window, cx| {
        let at = window.find_by_label("c.pdf").bounds().center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    app.window(|window, cx| window.press("secondary-k", cx));
    settle(&mut app);
    assert_eq!(app.cx.opened_path(), None);
}

/// What is below a film stays where it is when there is no frame of it.
#[gpui_kit::test]
fn film_keeps_its_room(cx: &mut TestAppContext) {
    let files = vec![file(1, "tour.mp4", "video/mp4")];
    let mut wide = single(media(1, "tour.mp4"));
    wide["attrs"]["width"] = json!(640);
    let (mut app, fake) = with_files(cx, files, vec![line("Nothing yet")]);
    let height = |app: &mut TestApp| {
        app.window(|window, _| {
            let all = window.find_all(("media", 2_usize));
            all.first().map(|it| it.bounds().size)
        })
    };
    wiki(&mut app, |store| {
        store.put_text(5, &text("Slate", vec![wide], 2)).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    let with_frame = height(&mut app);
    assert!(with_frame.is_some());
    fake.fails(Some(Asked::NotAllowed));
    wiki(&mut app, |store| {
        let new = FileOf {
            kind: "video/mp4".into(),
            ..newer(1, "tour.mp4")
        };
        store.put_files(&[new]).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert!(has_label(&mut app, "Open: tour.mp4"));
    assert_eq!(height(&mut app), with_frame);
}

#[gpui_kit::test]
fn file_of_an_unknown_blog_post(cx: &mut TestAppContext) {
    let other = FileOf {
        page: 9,
        ..file(1, "a.png", "image/png")
    };
    let mut there = media(1, "a.png");
    there["attrs"]["collection"] = json!("contentId-9");
    there["attrs"]["alt"] = json!("A wall of slate");
    let (mut app, fake) = with_files(cx, vec![], vec![line("Nothing yet")]);
    fake.blogs.lock().unwrap().push(9);
    fake.has("att1", png());
    *fake.list.lock().unwrap() = Some(vec![other]);
    wiki(&mut app, |store| {
        store
            .put_text(5, &text("Slate", vec![single(there)], 2))
            .unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    click_label(&mut app, "A wall of slate");
    settle(&mut app);
    // The viewer says what someone wrote about it too.
    assert!(has_label(&mut app, "a.png: A wall of slate"));
}

#[gpui_kit::test]
fn more_than_jirst_fetches(cx: &mut TestAppContext) {
    let files = vec![file(1, "a.png", "image/png")];
    let mut large = media(1, "a.png");
    large["attrs"]["__fileSize"] = json!(200_000_000);
    let (mut app, fake) = with_files(cx, files, vec![single(large)]);
    let before = notes(&mut app);
    click_label(&mut app, "Open: a.png");
    settle(&mut app);
    assert_eq!(fake.asked(), Vec::<String>::new());
    assert_eq!((notes(&mut app), app.cx.opened_path()), (before + 1, None));
}

fn remove_page(app: &mut TestApp) -> impl FnOnce() + Send + 'static {
    let shell = app.shell();
    let session = app.cx.read(|cx| shell.read(cx).session().clone());
    move || {
        let store = jirst_core::wiki::Store::open(&session.wiki_path(), &session.db_key);
        store.unwrap().remove(&[5]).unwrap();
    }
}

fn opened(app: &TestApp) -> Vec<String> {
    let folder = app.dir.path().join("opened");
    match folder.exists() {
        true => names_in(&folder),
        false => Vec::new(),
    }
}

/// The page becomes restricted while someone gets a file of it, and after that.
#[gpui_kit::test]
fn opened_file_of_a_restricted_page(cx: &mut TestAppContext) {
    let files = vec![
        file(1, "a.pdf", "application/pdf"),
        file(2, "b.exe", "application/pdf"),
        file(3, "c.pdf", "application/pdf"),
    ];
    let page = content(5, "Slate");
    let blocks = vec![inline(1, "a.pdf"), inline(2, "b.exe"), inline(3, "c.pdf")];
    let (mut app, fake) = with_files(cx, files, blocks);
    let folder = with_downloads(&mut app);
    for name in ["a.pdf", "b.exe"] {
        *fake.meanwhile.lock().unwrap() = Some(Box::new(remove_page(&mut app)));
        click_label(&mut app, name);
        settle(&mut app);
        assert_eq!(app.cx.opened_path(), None);
        assert_eq!(opened(&app), Vec::<String>::new());
        assert_eq!(names_in(&folder), Vec::<String>::new());
        wiki(&mut app, |store| {
            store.put_content(std::slice::from_ref(&page)).unwrap();
        });
    }
    click_label(&mut app, "c.pdf");
    settle(&mut app);
    assert!(app.cx.opened_path().unwrap().exists());
    remove_page(&mut app)();
    says(&mut app, WikiEvent::Gone(vec![5]));
    settle(&mut app);
    assert_eq!(opened(&app), Vec::<String>::new());
}

/// "Getting" stays while a file is on its way, and not after the page left.
#[gpui_kit::test]
fn message_about_a_slow_file(cx: &mut TestAppContext) {
    let files = vec![file(3, "c.pdf", "application/pdf")];
    let (mut app, _) = with_files(cx, files, vec![inline(3, "c.pdf")]);
    let before = notes(&mut app);
    on_page(&mut app, |page, cx| {
        page.media.update(cx, |media, cx| {
            media.say_when_slow("m3".into(), "c.pdf".into(), |_, _| true, cx);
        });
    });
    assert_eq!(notes(&mut app), before);
    app.wait(Duration::from_secs(1));
    app.wait(Duration::from_secs(30));
    assert_eq!(notes(&mut app), before + 1);
    wiki(&mut app, |store| store.remove(&[5]).unwrap());
    says(&mut app, WikiEvent::Gone(vec![5]));
    app.wait(Duration::from_secs(1));
    assert_eq!(notes(&mut app), before);
}

/// Confluence was asked about a file of another page, and that page leaves before the answer.
#[gpui_kit::test]
fn page_leaves_before_the_answer(cx: &mut TestAppContext) {
    let mut there = media(1, "a.png");
    there["attrs"]["collection"] = json!("contentId-9");
    let (mut app, fake) = with_files(cx, vec![], vec![single(there)]);
    *fake.list.lock().unwrap() = Some(vec![]);
    on_page(&mut app, |page, cx| {
        page.media.update(cx, |media, cx| {
            media.ask_again(cx);
            media.others_gone(&[9], cx);
        });
    });
    settle(&mut app);
    assert!(says_words(&mut app, "This file is gone: a.png"));
}

/// From the page of another one, with the palette.
#[gpui_kit::test]
fn file_from_search(cx: &mut TestAppContext) {
    let files = vec![
        file(1, "quarry.png", "image/png"),
        file(2, "prices.pdf", "application/pdf"),
    ];
    let blocks = vec![single(media(1, "quarry.png")), inline(2, "prices.pdf")];
    let (mut app, _) = with_files(cx, files, blocks);
    click_label(&mut app, "prices.pdf");
    settle(&mut app);
    let path = app.cx.opened_path();
    assert!(path.is_some());
    go(&mut app, 2);
    press(&mut app, "secondary-k");
    settle(&mut app);
    type_text(&mut app, "quarry.png");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(on_page(&mut app, |page, _| page.id), 5);
    assert!(is_on_screen(&mut app, "large-picture"));
    // Once: not again when someone comes back to the page.
    press(&mut app, "escape");
    settle(&mut app);
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "large-picture"));
}

fn open_found(app: &mut TestApp, id: &str) {
    let of = Of::File {
        id: id.into(),
        page: Some(5),
    };
    with(app, |shell, window, cx| {
        shell.open_found(&of, None, How::Here, window, cx);
    });
    settle(app);
}

#[gpui_kit::test]
fn file_that_comes_later(cx: &mut TestAppContext) {
    let (mut app, fake) = with_files(cx, vec![], vec![line("Slate")]);
    fake.has("att7", png());
    open_found(&mut app, "att7");
    assert!(!is_on_screen(&mut app, "large-picture"));
    let new = file(7, "late.png", "image/png");
    wiki(&mut app, |store| store.put_files(&[new]).unwrap());
    says(&mut app, WikiEvent::Changed(vec![5]));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    press(&mut app, "escape");
    settle(&mut app);
    // This one never comes.
    let before = notes(&mut app);
    open_found(&mut app, "att8");
    assert_eq!(notes(&mut app), before);
    app.wait(Duration::from_secs(10));
    settle(&mut app);
    assert_eq!(notes(&mut app), before + 1);
}

/// Someone can put a file on a page without showing it in the text.
#[gpui_kit::test]
fn file_from_details(cx: &mut TestAppContext) {
    let files = vec![
        file(1, "a.png", "image/png"),
        file(2, "b.pdf", "application/pdf"),
    ];
    let (mut app, _) = with_files(cx, files, vec![line("Slate")]);
    click_id(&mut app, "page-details");
    settle(&mut app);
    let is_at = |app: &mut TestApp, at: usize| {
        app.window(|window, _| window.find(("details-file", at)).focused() == Some(true))
    };
    let mut tabs = 0;
    while !is_at(&mut app, 0) {
        press(&mut app, "tab");
        tabs += 1;
        assert!(tabs < 30, "Tab doesn't come at the files");
    }
    press(&mut app, "enter");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "large-picture"));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "large-picture"));
    assert!(is_at(&mut app, 0));
    press(&mut app, "down");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(app.cx.opened_path().is_some());
}
