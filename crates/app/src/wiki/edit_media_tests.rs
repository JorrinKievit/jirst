//! Pictures, files and links in the editor. What goes to Confluence is tested in the core.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::{
    ClipboardEntry, ClipboardItem, ClipboardString, Context, Image, ImageFormat, Modifiers,
    MouseButton, TestAppContext, VisualTestContext, point, px, test::TestWindowExt,
};
use jirst_core::{
    adf,
    editor::{Act, Selection, Spot},
    edits::is_new,
    wiki::{Asked, Content, WikiEvent},
};
use serde_json::{Value, json};

use super::{
    edit::EditPage,
    edit_media::Goes,
    media_tests::{Fake, file, media, png, png_of, single},
    page::PageView,
    page_tests::{
        SITE, click_id, content, go, heading, line, on_page, open as open_site, says, settle, text,
        version, wiki, with,
    },
};
use crate::{
    board::tests::{has_label, is_on_screen, press, type_text},
    editor::{RichTextEvent, Wants},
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

fn stored(app: &mut TestApp) {
    app.wait(std::time::Duration::from_millis(1100));
    settle(app);
}

fn in_editor<R>(
    app: &mut TestApp,
    act: impl FnOnce(&mut EditPage, &mut gpui_kit::Window, &mut Context<EditPage>) -> R,
) -> R {
    let editor = on_page(app, |page, _| page.editor.clone()).expect("the editor is open");
    let done = app.window(|window, cx| editor.update(cx, |it, cx| act(it, window, cx)));
    settle(app);
    done
}

/// An editor on page 4, with the caret in this text.
fn write_on(app: &mut TestApp, blocks: Vec<Value>) {
    wiki(app, |store| {
        store.put_text(4, &text("Below it", blocks, 1)).unwrap();
    });
    go(app, 4);
    press(app, "e");
    settle(app);
    press(app, "secondary-end");
}

fn doc(app: &mut TestApp) -> Value {
    in_editor(app, |it, _, cx| it.doc(cx))
}

/// The ids of the pictures and files, in order.
fn ids(app: &mut TestApp) -> Vec<String> {
    let blocks = adf::read(&doc(app));
    let all = adf::media_in(&blocks).into_iter();
    all.filter_map(|it| it.media_id.clone()).collect()
}

fn files_that_go(app: &mut TestApp) -> usize {
    let edits = wiki(app, |store| store.edits().unwrap());
    edits.iter().filter(|it| it.step == "file").count()
}

fn paste_picture(app: &mut TestApp) {
    let picture = ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, png()));
    app.cx.write_to_clipboard(ClipboardItem {
        entries: vec![picture],
    });
    press(app, "secondary-v");
    stored(app);
}

pub(super) fn drop_files(app: &mut TestApp, paths: Vec<PathBuf>) {
    in_editor(app, |it, _, cx| {
        it.text
            .update(cx, |_, cx| cx.emit(RichTextEvent::Files(paths)));
    });
    stored(app);
}

fn on_disk(app: &mut TestApp, name: &str, bytes: &[u8]) -> PathBuf {
    let path = app.dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn said(app: &mut TestApp) -> String {
    with(app, |shell, _, _| shell.last_said())
}

/// Selects the picture or file with this number.
fn press_media(app: &mut TestApp, wants: fn(Spot) -> Wants) -> Spot {
    in_editor(app, |it, _, cx| {
        it.text.update(cx, |text, cx| {
            let nodes = text.editor().nodes();
            let spots = nodes.iter().map(|it| Spot {
                text: it.key(),
                at: 0,
            });
            let at = spots
                .into_iter()
                .find(|at| text.editor().media_at(*at).is_some());
            let at = at.expect("a picture");
            cx.emit(RichTextEvent::Wants(wants(at)));
            at
        })
    })
}

#[gpui_kit::test]
fn picture_then_publish_offline(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("Short")]);
    paste_picture(&mut app);
    let new = ids(&mut app);
    assert!(new[0].starts_with("jirst:"), "{new:?}");
    let shape = doc(&mut app)["content"][1]["content"][0]["attrs"]["width"].clone();
    assert!(shape.as_u64().is_some_and(|it| it > 0), "{shape}");
    // It shows from this computer, and nothing goes out by itself.
    let is_ready = |app: &mut TestApp| {
        on_page(app, |page, cx| {
            let media = page.media.read(cx);
            let doc = json!({"type": "doc", "content": [single(json!({"type": "media",
                "attrs": {"type": "file", "id": new[0], "collection": "contentId-4"}}))]});
            let blocks = adf::read(&doc);
            let picture = media.known.borrow_mut().look(adf::media_in(&blocks)[0]);
            matches!(picture, crate::panel::rich_text::Picture::Ready(_))
        })
    };
    assert!(is_ready(&mut app));
    assert_eq!(files_that_go(&mut app), 0);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(files_that_go(&mut app), 1);
    let steps = wiki(&mut app, |store| store.edits().unwrap());
    assert_eq!(steps.last().unwrap().step, "publish", "after its file");
    assert!(on_page(&mut app, |page, _| page.editor.is_none()));
    assert!(is_ready(&mut app), "the page shows it too");
}

#[gpui_kit::test]
fn delete_and_undo_a_new_picture(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("Short")]);
    paste_picture(&mut app);
    let new = ids(&mut app);
    press(&mut app, "secondary-z");
    assert!(ids(&mut app).is_empty());
    stored(&mut app);
    press(&mut app, "secondary-shift-z");
    assert_eq!(ids(&mut app), new);
    press(&mut app, "secondary-z");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(files_that_go(&mut app), 0, "it is in no text");
}

#[gpui_kit::test]
fn same_picture_twice(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("Short")]);
    let one = on_disk(&mut app, "roof.png", &png());
    drop_files(&mut app, vec![one.clone()]);
    drop_files(&mut app, vec![one]);
    let both = ids(&mut app);
    assert_eq!((both.len(), &both[0]), (2, &both[1]));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(files_that_go(&mut app), 1);
}

#[gpui_kit::test]
fn twenty_pictures_at_once(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("Short"), line("After")]);
    let mut paths: Vec<_> = (1..=20)
        .map(|at| on_disk(&mut app, &format!("{at}.png"), &png_of(100 + at, 80)))
        .collect();
    paths.push(on_disk(&mut app, "notes.txt", b"words"));
    paths.push(app.dir.path().to_path_buf());
    let steps = in_editor(&mut app, |it, _, cx| it.text.read(cx).steps());
    drop_files(&mut app, paths);
    let doc = doc(&mut app);
    let kinds: Vec<_> = doc["content"].as_array().unwrap().iter().collect();
    let widths = kinds.iter().filter(|it| it["type"] == "mediaSingle");
    let widths: Vec<_> = widths
        .map(|it| it["content"][0]["attrs"]["width"].clone())
        .collect();
    assert_eq!(
        widths,
        (101..=120).map(|it| json!(it)).collect::<Vec<_>>(),
        "in order"
    );
    assert!(
        kinds.iter().any(|it| it["type"] == "mediaGroup"),
        "a file is a tile"
    );
    // One step back takes them all away.
    let now = in_editor(&mut app, |it, _, cx| it.text.read(cx).steps());
    assert_eq!(now, steps + 1);
    assert!(
        has_label(&mut app, "Confluence doesn't take folders")
            || said(&mut app).contains("folders")
    );
    press(&mut app, "secondary-z");
    assert!(ids(&mut app).is_empty());
}

/// Page 5 has a picture and page 4 is empty. Copies all of page 5, and pastes it on page 4.
fn copy_over(app: &mut TestApp, trouble: Option<Asked>) {
    let files = vec![file(1, "slate.png", "image/png")];
    let fake = Arc::new(Fake::default());
    fake.has("att1", png());
    wiki(app, |store| {
        store.put_content(&[content(5, "Slate")]).unwrap();
        store.put_files(&files).unwrap();
        let blocks = vec![line("Look"), single(media(1, "slate.png"))];
        store.put_text(5, &text("Slate", blocks, 1)).unwrap();
        store
            .put_text(4, &text("Below it", vec![line("Short")], 1))
            .unwrap();
    });
    go(app, 5);
    press(app, "e");
    settle(app);
    press(app, "secondary-a");
    press(app, "secondary-c");
    go(app, 4);
    fake.fails(trouble);
    on_page(app, |page, cx| {
        page.media.update(cx, |media, _| media.ask = Some(fake));
    });
    press(app, "e");
    settle(app);
    press(app, "secondary-end");
    press(app, "secondary-v");
    stored(app);
}

#[gpui_kit::test]
fn media_from_another_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    copy_over(&mut app, None);
    // Confluence shows a file only on its own page, so this page gets one too.
    let new = ids(&mut app);
    assert!(new.len() == 1 && new[0].starts_with("jirst:"), "{new:?}");
    let doc = doc(&mut app);
    assert!(adf::plain(&doc).contains("Look"));
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(files_that_go(&mut app), 1);
}

#[gpui_kit::test]
fn media_from_another_page_offline(cx: &mut TestAppContext) {
    let mut app = open(cx);
    copy_over(&mut app, Some(Asked::Offline));
    assert!(ids(&mut app).is_empty());
    let words = adf::plain(&doc(&mut app));
    assert!(
        words.contains("Look") && words.contains("slate.png"),
        "{words}"
    );
}

#[gpui_kit::test]
fn typing_while_a_paste_gets_its_files(cx: &mut TestAppContext) {
    let mut app = open(cx);
    copy_over(&mut app, None);
    press(&mut app, "secondary-home");
    press(&mut app, "shift-end");
    in_editor(&mut app, |it, window, cx| {
        it.does(&Wants::PasteWithFiles, window, cx);
        it.text.update(cx, |text, cx| {
            text.act(Act::Type("Written meanwhile".into()), window, cx);
        });
    });
    stored(&mut app);
    let words = adf::plain(&doc(&mut app));
    assert!(words.contains("Written meanwhile"), "{words}");
    assert!(words.contains("Look"), "{words}");
}

/// The links in the text: their address, and their words when it isn't a title.
fn links(app: &mut TestApp) -> Vec<(String, Option<String>)> {
    let mut all = Vec::new();
    let doc = doc(app);
    let mut left = vec![&doc];
    while let Some(node) = left.pop() {
        if let Some(url) = node["attrs"]["url"].as_str() {
            all.push((url.into(), None));
        }
        for mark in node["marks"].as_array().into_iter().flatten() {
            if let Some(url) = mark["attrs"]["href"].as_str() {
                all.push((url.into(), node["text"].as_str().map(String::from)));
            }
        }
        left.extend(node["content"].as_array().into_iter().flatten().rev());
    }
    all
}

#[gpui_kit::test]
fn link_to_a_heading_that_changes(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // A caption is read as a block of its own, and the editor has none for it.
    let mut picture = single(media(1, "slate.png"));
    let caption = json!({"type": "caption", "content": [{"type": "text", "text": "Roof"}]});
    picture["content"].as_array_mut().unwrap().push(caption);
    write_on(&mut app, vec![picture, heading("Far away"), line("See ")]);
    press(&mut app, "secondary-k");
    settle(&mut app);
    type_text(&mut app, "#far");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(
        links(&mut app),
        [("#Far-away".into(), Some("Far away".into()))]
    );
    let follow = |app: &mut TestApp| {
        in_editor(app, |it, window, cx| {
            it.does(&Wants::Open("#Far-away".into()), window, cx);
        });
    };
    follow(&mut app);
    assert!(!said(&mut app).contains("isn't on the page"));
    // The caret is there now.
    press(&mut app, "end");
    type_text(&mut app, " indeed");
    assert!(adf::plain(&doc(&mut app)).contains("Far away indeed"));
    follow(&mut app);
    assert!(said(&mut app).contains("isn't on the page any more"));
}

#[gpui_kit::test]
fn javascript_address(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![single(media(1, "slate.png")), line("Short")]);
    let before = doc(&mut app);
    press(&mut app, "secondary-k");
    settle(&mut app);
    type_text(&mut app, "javascript:alert(1)");
    settle(&mut app);
    press(&mut app, "enter");
    click_id(&mut app, "put-link");
    assert_eq!(doc(&mut app), before);
    click_id(&mut app, "cancel-form");
    // The link of a picture is the same.
    press_media(&mut app, Wants::Media);
    click_id(&mut app, "picture-link");
    type_text(&mut app, "javascript:alert(1)");
    click_id(&mut app, "save-media");
    assert!(is_on_screen(&mut app, "save-media"), "it says why");
    assert_eq!(doc(&mut app), before);
}

#[gpui_kit::test]
fn pasted_address(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("See ")]);
    let url = format!("{SITE}/wiki/spaces/HR/pages/2/Long");
    let paste = |app: &mut TestApp| {
        let text = ClipboardEntry::String(ClipboardString::new(url.clone()));
        app.cx.write_to_clipboard(ClipboardItem {
            entries: vec![text],
        });
        press(app, "secondary-v");
        settle(app);
    };
    paste(&mut app);
    assert_eq!(links(&mut app), [(url.clone(), None)], "with its title");
    press(&mut app, "secondary-z");
    assert_eq!(
        links(&mut app),
        [(url.clone(), Some(url.clone()))],
        "plain again"
    );
    press(&mut app, "secondary-z");
    assert!(links(&mut app).is_empty());

    // Someone chooses words for this site, and that stays.
    press(&mut app, "secondary-k");
    settle(&mut app);
    type_text(&mut app, "long");
    settle(&mut app);
    click_id(&mut app, "link-as-words");
    click_id(&mut app, "put-link");
    let all = links(&mut app);
    assert!(all[0].0.starts_with(&url), "{all:?}");
    assert_eq!(all[0].1.as_deref(), Some("Long page"));
    press(&mut app, "secondary-z");
    paste(&mut app);
    assert_eq!(links(&mut app), [(url.clone(), Some(url.clone()))]);
}

#[gpui_kit::test]
fn selected_words_stay(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("Short")]);
    press(&mut app, "secondary-a");
    press(&mut app, "secondary-k");
    settle(&mut app);
    type_text(&mut app, "AB-3");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    let url = format!("{SITE}/browse/AB-3");
    assert_eq!(links(&mut app), [(url, Some("Short".into()))]);
    // The keyboard is in the text again.
    type_text(&mut app, "!");
    assert!(adf::plain(&doc(&mut app)).contains("Short!"));
}

#[gpui_kit::test]
fn page_that_does_not_exist(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("See ")]);
    type_text(&mut app, "[Roof plan] ");
    let url = links(&mut app).remove(0).0;
    let is_missing = |app: &mut TestApp| on_page(app, |page, _| (page.around.is_missing)(&url));
    assert!(is_missing(&mut app));
    assert!(url.contains("spaceKey=HR"), "{url}");
    press(&mut app, "secondary-enter");
    settle(&mut app);
    // Kim is someone else.
    let made = |app: &mut TestApp| {
        wiki(app, |store| {
            store.put_content(&[content(90, "Roof plan")]).unwrap();
            store
                .put_text(90, &text("Roof plan", vec![line("a")], 1))
                .unwrap();
        });
        says(
            app,
            WikiEvent::Made {
                was: 1 << 63,
                id: 90,
            },
        );
        settle(app);
    };
    let me = with(&mut app, |shell, _, _| {
        shell.session().account.account_id.clone()
    });
    made(&mut app);
    assert!(!is_on_screen(&mut app, "point-links"), "not my page");
    wiki(&mut app, |store| {
        let mine = Content {
            parent: Some(2),
            owner: Some(me),
            ..content(4, "Below it")
        };
        store.put_content(&[mine]).unwrap();
    });
    press(&mut app, "e");
    settle(&mut app);
    made(&mut app);
    assert!(!is_missing(&mut app), "it is there now");
    // Nothing changes behind a dialog, and the button comes back.
    in_editor(&mut app, |it, window, cx| {
        let over = it.text.read(cx).editor().selection();
        it.does(&Wants::Link { over, url: None }, window, cx)
    });
    let note = "point-links";
    click_id(&mut app, note);
    stored(&mut app);
    assert!(links(&mut app).remove(0).0.contains("Roof"), "not yet");
    click_id(&mut app, "cancel-form");
    settle(&mut app);
    click_id(&mut app, note);
    stored(&mut app);
    let now = links(&mut app).remove(0);
    assert_eq!(
        now,
        (
            format!("{SITE}/wiki/spaces/HR/pages/90/Roof+plan"),
            Some("Roof plan".into())
        )
    );
}

#[gpui_kit::test]
fn look_of_a_picture(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("Short"), single(media(1, "slate.png"))]);
    let steps = in_editor(&mut app, |it, _, cx| it.text.read(cx).steps());
    press_media(&mut app, Wants::Media);
    // The caption has the keyboard.
    type_text(&mut app, "A roof");
    click_id(&mut app, "place-wrap-right");
    click_id(&mut app, "border-medium");
    click_id(&mut app, "picture-width");
    press(&mut app, "secondary-a");
    type_text(&mut app, "20");
    click_id(&mut app, "save-media");
    assert!(is_on_screen(&mut app, "save-media"), "too narrow");
    click_id(&mut app, "picture-width");
    press(&mut app, "secondary-a");
    type_text(&mut app, "120");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "save-media"));
    let doc = doc(&mut app);
    let picture = &doc["content"][1];
    assert_eq!(picture["attrs"]["layout"], "wrap-right");
    assert_eq!(picture["attrs"]["width"], 120);
    assert_eq!(picture["content"][0]["marks"][0]["attrs"]["size"], 2.);
    assert_eq!(picture["content"][1]["content"][0]["text"], "A roof");
    let now = in_editor(&mut app, |it, _, cx| it.text.read(cx).steps());
    assert_eq!(now, steps + 1, "one step");

    // And then in the line.
    let at = press_media(&mut app, Wants::Media);
    click_id(&mut app, "show-as-in-the-line");
    click_id(&mut app, "save-media");
    let raw = in_editor(&mut app, |it, _, cx| it.doc(cx));
    assert_eq!(
        raw["content"][1]["content"][0]["type"], "mediaInline",
        "{at:?}"
    );
}

#[gpui_kit::test]
fn the_link_key_on_a_picture(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![single(media(1, "slate.png")), line("Short")]);
    press(&mut app, "secondary-home");
    press(&mut app, "secondary-k");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "save-media"), "its options");
    assert!(!is_on_screen(&mut app, "put-link"));
}

#[gpui_kit::test]
fn anchor(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let place = json!({"type": "inlineExtension", "attrs": {
        "extensionType": "com.atlassian.confluence.macro.core", "extensionKey": "anchor",
        "parameters": {"macroParams": {"": {"value": "my prices"}}}}});
    write_on(
        &mut app,
        vec![json!({"type": "paragraph", "content": [place]})],
    );
    // A link to it.
    press(&mut app, "secondary-k");
    settle(&mut app);
    type_text(&mut app, "#my pri");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    // With a space in it, Confluence keeps only the `#`.
    assert_eq!(
        links(&mut app),
        [("#my%20prices".into(), Some("my prices".into()))]
    );
    in_editor(&mut app, |it, window, cx| {
        it.does(&Wants::Open("#my%20prices".into()), window, cx);
    });
    assert!(!said(&mut app).contains("isn't on the page"));
}

#[gpui_kit::test]
fn file_of_this_page_again(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        let own = jirst_core::wiki::FileOf {
            page: 4,
            ..file(1, "plan.pdf", "application/pdf")
        };
        store.put_files(&[own]).unwrap();
    });
    write_on(&mut app, vec![line("Short")]);
    in_editor(&mut app, |it, window, cx| {
        it.does(&Wants::FilesOfPage, window, cx)
    });
    type_text(&mut app, "plan");
    settle(&mut app);
    press(&mut app, "enter");
    stored(&mut app);
    assert_eq!(ids(&mut app), ["m1"]);
    press(&mut app, "secondary-enter");
    settle(&mut app);
    assert_eq!(files_that_go(&mut app), 0, "Confluence has it");
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![single(media(1, "slate.png")), line("Short")]);
    press_media(&mut app, Wants::Media);
    for label in [
        "Caption",
        "Place: Center",
        "Width in pixels",
        "Height in pixels",
        "Border: Thin",
        "Description for screen readers",
        "Link",
        "Show as: Picture",
    ] {
        assert!(has_label(&mut app, label), "{label}");
    }
    click_id(&mut app, "cancel-form");
    press(&mut app, "secondary-k");
    settle(&mut app);
    for label in ["Show as: Title", "Words"] {
        assert!(has_label(&mut app, label), "{label}");
    }
    type_text(&mut app, "long");
    settle(&mut app);
    assert!(has_label(&mut app, "Long page, Page in People"));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "put-link"));
}

/// Someone else publishes page 4.
fn theirs(app: &mut TestApp, blocks: Vec<Value>, number: u64) {
    wiki(app, |store| {
        let new = Content {
            version: Some(version(number)),
            changed_by: Some("sam".into()),
            ..content(4, "Below it")
        };
        store.put_content(&[new]).unwrap();
        let new = text("Below it", blocks, number);
        store.put_text(4, &new).unwrap();
    });
    says(app, WikiEvent::Changed(vec![4]));
    settle(app);
}

#[gpui_kit::test]
fn theirs_comes_while_a_dialog_is_open(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("Our price")]);
    type_text(&mut app, "s");
    stored(&mut app);
    for _ in 0..6 {
        press(&mut app, "shift-left");
    }
    press(&mut app, "secondary-k");
    settle(&mut app);
    theirs(&mut app, vec![line("From Sam"), line("Our price")], 2);
    stored(&mut app);
    assert!(!adf::plain(&doc(&mut app)).contains("Sam"), "it waits");
    type_text(&mut app, "https://example.com/list");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    let link = [(
        "https://example.com/list".to_string(),
        Some("prices".to_string()),
    )];
    assert_eq!(links(&mut app), link);
    stored(&mut app);
    stored(&mut app);
    stored(&mut app);
    // And then it does come.
    let words = adf::plain(&doc(&mut app));
    assert!(
        words.contains("From Sam") && words.contains("Our prices"),
        "{words}"
    );
    assert_eq!(links(&mut app), link);
}

#[gpui_kit::test]
fn publish_waits_for_a_paste(cx: &mut TestAppContext) {
    let mut app = open(cx);
    copy_over(&mut app, None);
    in_editor(&mut app, |it, window, cx| {
        it.does(&Wants::PasteWithFiles, window, cx);
        // Twice would be there twice.
        it.does(&Wants::PasteWithFiles, window, cx);
        it.publish(Default::default(), window, cx);
    });
    assert!(said(&mut app).contains("still coming"));
    stored(&mut app);
    assert!(on_page(&mut app, |page, _| page.editor.is_some()));
    assert_eq!(ids(&mut app).len(), 2);
    // The editor goes before it is there.
    let editor = on_page(&mut app, |page, _| page.editor.clone()).unwrap();
    app.window(|window, cx| {
        editor.update(cx, |it, cx| {
            it.does(&Wants::PasteWithFiles, window, cx);
            it.in_page(PageView::leave_editor, window, cx);
        });
        drop(editor);
    });
    stored(&mut app);
    let said = said(&mut app);
    assert!(said.contains("before what you pasted"), "{said}");
}

#[gpui_kit::test]
fn change_only_the_words_of_a_link(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let urls = ["#Plan", "#Far-away", "#Gone", "mailto:kim@example.com"];
    let lines = urls.map(|url| {
        json!({"type": "paragraph", "content": [{"type": "text", "text": "Some words",
            "marks": [{"type": "link", "attrs": {"href": url}}]}]})
    });
    let headings = ["Planning", "Plan", "Far away"].map(heading);
    write_on(&mut app, headings.into_iter().chain(lines).collect());
    for up in 0..urls.len() {
        press(&mut app, "secondary-end");
        for _ in 0..up {
            press(&mut app, "up");
        }
        press(&mut app, "home");
        press(&mut app, "right");
        press(&mut app, "secondary-k");
        settle(&mut app);
        click_id(&mut app, "link-words");
        press(&mut app, "secondary-a");
        type_text(&mut app, "Other words");
        press(&mut app, "enter");
        settle(&mut app);
        assert!(!is_on_screen(&mut app, "put-link"), "{up}");
    }
    let wanted = urls.map(|url| (url.to_string(), Some("Other words".to_string())));
    assert_eq!(links(&mut app), wanted);
}

#[gpui_kit::test]
fn email_address_and_a_title_with_a_hash(cx: &mut TestAppContext) {
    let mut app = open(cx);
    wiki(&mut app, |store| {
        store.put_content(&[content(77, "C# guide")]).unwrap();
        store
            .put_text(77, &text("C# guide", vec![line("a")], 1))
            .unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![77]));
    settle(&mut app);
    write_on(&mut app, vec![line("Mail ")]);
    let url = "mailto:kim@example.com";
    app.cx
        .write_to_clipboard(ClipboardItem::new_string(url.into()));
    press(&mut app, "secondary-v");
    settle(&mut app);
    assert_eq!(links(&mut app), [(url.into(), Some(url.into()))]);
    type_text(&mut app, " ");
    press(&mut app, "secondary-k");
    settle(&mut app);
    type_text(&mut app, "C# guide");
    settle(&mut app);
    press(&mut app, "enter");
    settle(&mut app);
    let all = links(&mut app);
    assert!(all.iter().any(|it| it.0.contains("/pages/77/")), "{all:?}");
}

#[gpui_kit::test]
fn picture_options_with_a_wrong_width(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![single(media(1, "slate.png")), line("Short")]);
    let before = doc(&mut app);
    press_media(&mut app, Wants::Media);
    // The caption is lost only after a question.
    type_text(&mut app, "A roof");
    press(&mut app, "escape");
    settle(&mut app);
    assert!(has_label(&mut app, "Keep editing"));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "save-media"));
    assert_eq!(doc(&mut app), before);
    click_id(&mut app, "picture-width");
    press(&mut app, "secondary-a");
    type_text(&mut app, "5");
    click_id(&mut app, "show-as-in-the-line");
    click_id(&mut app, "save-media");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "save-media"));
    assert_eq!(ids(&mut app).len(), 1);
}

#[gpui_kit::test]
fn caption_goes_along_in_the_line(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![single(media(1, "slate.png")), line("Short")]);
    press_media(&mut app, Wants::Media);
    type_text(&mut app, "A roof");
    click_id(&mut app, "show-as-in-the-line");
    click_id(&mut app, "save-media");
    settle(&mut app);
    let now = doc(&mut app);
    assert_eq!(now["content"][0]["type"], "paragraph");
    assert!(adf::plain(&now).contains("A roof"), "{now}");
}

#[gpui_kit::test]
fn paste_waits_for_a_dialog(cx: &mut TestAppContext) {
    let mut app = open(cx);
    copy_over(&mut app, None);
    let start = json!([line("Our prices")]);
    in_editor(&mut app, |it, _, cx| {
        let new = json!({"type": "doc", "version": 1, "content": start});
        it.text.update(cx, |text, cx| text.take(&new, cx));
    });
    press(&mut app, "secondary-home");
    let editor = on_page(&mut app, |page, _| page.editor.clone()).unwrap();
    app.window(|window, cx| {
        editor.update(cx, |it, cx| {
            it.does(&Wants::PasteWithFiles, window, cx);
            // The last word, before the files are there.
            let key = it.text.read(cx).editor().selection().head.text;
            let spot = |at| Spot { text: key, at };
            let over = Selection {
                anchor: spot(4),
                head: spot(10),
            };
            it.does(&Wants::Link { over, url: None }, window, cx);
        });
    });
    drop(editor);
    stored(&mut app);
    assert!(is_on_screen(&mut app, "put-link"));
    let words = |app: &mut TestApp| {
        let doc = in_editor(app, |it, _, cx| it.text.read(cx).document());
        adf::plain(&doc.unwrap())
    };
    assert!(!words(&mut app).contains("Look"), "it waits");
    type_text(&mut app, "https://example.com/list");
    settle(&mut app);
    press(&mut app, "enter");
    stored(&mut app);
    let words = words(&mut app);
    assert!(words.contains("Look") && words.contains("Our "), "{words}");
    assert_eq!(
        links(&mut app),
        [("https://example.com/list".into(), Some("prices".into()))]
    );
}

#[gpui_kit::test]
fn open_closes_the_popup(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let link = json!({"type": "paragraph", "content": [
        {"type": "inlineCard", "attrs": {"url": "#Far-away"}}]});
    write_on(&mut app, vec![heading("Far away"), link]);
    press(&mut app, "shift-left");
    press(&mut app, "enter");
    assert!(is_on_screen(&mut app, "open-link"));
    press(&mut app, "enter");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "open-link"));
    type_text(&mut app, "Not ");
    assert!(adf::plain(&doc(&mut app)).contains("Not Far away"));
}

#[gpui_kit::test]
fn pull_at_a_side(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![line("Short")]);
    let width = |app: &mut TestApp| {
        let doc = in_editor(app, |it, _, cx| it.text.read(cx).document());
        doc.unwrap()["content"][0]["attrs"]["width"].clone()
    };
    // How much wider it gets for 40 pixels to the right.
    for (layout, side, by) in [
        ("center", "resize-right", 80),
        ("center", "resize-left", -80),
        ("align-start", "resize-right", 40),
        ("align-end", "resize-left", -40),
    ] {
        let mut picture = single(media(1, "slate.png"));
        picture["attrs"] = json!({"layout": layout, "width": 200, "widthType": "pixel"});
        picture["content"][0]["attrs"]["width"] = 400.into();
        picture["content"][0]["attrs"]["height"] = 200.into();
        // The one below it isn't selected.
        let below = single(media(2, "other.png"));
        let new = json!({"type": "doc", "version": 1, "content": [picture, below, line("Short")]});
        in_editor(&mut app, |it, _, cx| {
            it.text.update(cx, |text, cx| text.take(&new, cx));
        });
        press(&mut app, "secondary-home");
        press(&mut app, "shift-right");
        let at = app.window(|window, _| window.find(side).bounds().center());
        let to = point(at.x + px(40.), at.y);
        let pull = |app: &mut TestApp| {
            let mut window = VisualTestContext::from_window(app.handle, app.cx);
            window.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
            // It follows the mouse from the next frame on.
            settle(app);
            let mut window = VisualTestContext::from_window(app.handle, app.cx);
            window.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        };
        pull(&mut app);
        assert!(is_on_screen(&mut app, "resize-width"));
        press(&mut app, "escape");
        let let_go = |app: &mut TestApp| {
            let mut window = VisualTestContext::from_window(app.handle, app.cx);
            window.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        };
        let_go(&mut app);
        assert_eq!(width(&mut app), 200, "{layout} {side}: nothing changed");
        pull(&mut app);
        let_go(&mut app);
        settle(&mut app);
        assert_eq!(width(&mut app), 200 + by, "{layout} {side}");
    }
}

#[gpui_kit::test]
fn replace_a_picture(cx: &mut TestAppContext) {
    let mut app = open(cx);
    write_on(&mut app, vec![single(media(1, "slate.png")), line("Short")]);
    let was = ids(&mut app);
    let (new, notes) = (
        on_disk(&mut app, "new.png", &png_of(90, 40)),
        on_disk(&mut app, "notes.txt", b"words"),
    );
    let replace = |app: &mut TestApp, path: PathBuf, was: String| {
        in_editor(app, |it, window, cx| {
            let nodes = it.text.read(cx).editor().nodes();
            let at = Spot {
                text: nodes[0].key(),
                at: 0,
            };
            let goes = Goes::For(at, Some(was));
            it.take_files(RichTextEvent::Files(vec![path]), goes, window, cx);
        });
        stored(app);
    };
    replace(&mut app, notes, was[0].clone());
    assert_eq!(ids(&mut app), was);
    assert!(said(&mut app).contains("Only another picture"));
    replace(&mut app, new.clone(), was[0].clone());
    let now = ids(&mut app);
    assert!(now.len() == 1 && now[0].starts_with("jirst:"), "{now:?}");
    // It is another one by the time that the file is there.
    replace(&mut app, new, was[0].clone());
    assert_eq!(ids(&mut app), now);
    assert!(said(&mut app).contains("isn't there any more"));
}

#[gpui_kit::test]
fn red_link_and_a_page_with_another_title(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let me = with(&mut app, |shell, _, _| {
        shell.session().account.account_id.clone()
    });
    wiki(&mut app, |store| {
        let mine = Content {
            parent: Some(2),
            owner: Some(me),
            ..content(4, "Below it")
        };
        store.put_content(&[mine]).unwrap();
    });
    write_on(&mut app, vec![line("See ")]);
    type_text(&mut app, "[Roof plan] ");
    let url = links(&mut app).remove(0).0;
    in_editor(&mut app, |it, window, cx| {
        it.does(&Wants::Open(url), window, cx);
    });
    settle(&mut app);
    click_id(&mut app, "create-missing");
    settle(&mut app);
    let id = on_page(&mut app, |page, _| page.id);
    assert!(is_new(id));
    stored(&mut app);
    // It gets another title before it is published.
    wiki(&mut app, |store| {
        store
            .put_content(&[content(90, "Plan of the roof")])
            .unwrap();
        let new = text("Plan of the roof", vec![line("a")], 1);
        store.put_text(90, &new).unwrap();
    });
    says(&mut app, WikiEvent::Made { was: id, id: 90 });
    settle(&mut app);
    click_id(&mut app, "point-links");
    stored(&mut app);
    let text = wiki(&mut app, |store| store.shown(4).unwrap());
    let layers = wiki(&mut app, |store| store.layers(4).unwrap());
    let all = format!(
        "{} {:?}",
        text.unwrap().doc,
        layers
            .iter()
            .map(|it| it.text.doc.clone())
            .collect::<Vec<_>>()
    );
    assert!(all.contains("/pages/90/"), "{all}");
}
