//! Presenter mode.

use std::time::Duration;

use gpui_kit::{
    Focusable, MouseButton, TestAppContext, component::ActiveTheme, point, px, size,
    test::TestEventExt,
};
use jirst_core::wiki::WikiEvent;
use serde_json::{Value, json};

use super::page_tests::{
    SITE, content, follow, go, heading, line, long, on_page, open, says, settle, text, top,
    version, wiki, with,
};
use crate::{
    board::tests::{self, click_label, has_label, is_on_screen, type_text},
    testing::TestApp,
    wiki::links::How,
};

/// One key after the other.
fn press(app: &mut TestApp, keys: &str) {
    for key in keys.split(' ') {
        tests::press(app, key);
    }
}

/// Reads on in the page itself.
fn page_down(app: &mut TestApp) {
    with(app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).focus(cx).focus(window, cx);
    });
    press(app, "pagedown");
    settle(app);
}

const KEY: &str = "secondary-alt-r";

fn put(app: &mut TestApp, body: Vec<Value>, number: u64) {
    wiki(app, |store| {
        let mut page = content(3, "Talk");
        page.version = Some(version(number));
        store.put_content(&[page]).unwrap();
        store.put_text(3, &text("Talk", body, number)).unwrap();
    });
    says(app, WikiEvent::Changed(vec![3]));
    settle(app);
}

fn talk() -> Vec<Value> {
    vec![
        line("Welcome"),
        heading("Plan"),
        line("What we do"),
        heading("Costs"),
        line("What it takes"),
        heading("End"),
    ]
}

/// Page 3 in presenter mode.
fn present(app: &mut TestApp, body: Vec<Value>) {
    put(app, body, 2);
    go(app, 3);
    press(app, KEY);
    settle(app);
    assert!(is_on_screen(app, "presenter"));
}

fn is_at(app: &mut TestApp, part: &str) -> bool {
    settle(app);
    has_label(app, &format!("{part}. Choose a part"))
}

/// The blocks that aren't faint, when others are.
fn lit(app: &mut TestApp) -> Option<std::ops::Range<usize>> {
    with(app, |shell, _, cx| {
        let presenter = shell.presenting.as_ref().unwrap().read(cx);
        presenter.reader.read(cx).lit()
    })
}

/// The first row in view, where 0 is the title, and how far in it.
fn place(app: &mut TestApp) -> (usize, f32) {
    settle(app);
    with(app, |shell, _, cx| {
        let presenter = shell.presenting.as_ref().unwrap().read(cx);
        let top = presenter.reader.read(cx).list().logical_scroll_top();
        (top.item_ix, f32::from(top.offset_in_item))
    })
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx);
    present(&mut app, talk());
    assert!(is_at(&mut app, "Start of the page"));
    for (key, part) in [
        ("right", "Part 1 of 4, Welcome"),
        ("down", "Part 2 of 4, Plan"),
        ("enter", "Part 3 of 4, Costs"),
        ("space", "Part 4 of 4, End"),
        // There is nothing after it.
        ("pagedown", "Part 4 of 4, End"),
        ("left", "Part 3 of 4, Costs"),
        ("up", "Part 2 of 4, Plan"),
        ("shift-space", "Part 1 of 4, Welcome"),
        ("pageup", "Start of the page"),
        ("left", "Start of the page"),
        ("end", "Part 4 of 4, End"),
        ("home", "Start of the page"),
    ] {
        press(&mut app, key);
        assert!(is_at(&mut app, part), "{key}");
        let wanted = match part {
            "Part 1 of 4, Welcome" => Some(0..1),
            "Part 2 of 4, Plan" => Some(1..3),
            "Part 3 of 4, Costs" => Some(3..5),
            "Part 4 of 4, End" => Some(5..6),
            _ => None,
        };
        assert_eq!(lit(&mut app), wanted, "{key}");
    }
    // The shortcuts of the window don't work, because nobody could see what they do.
    press(&mut app, "secondary-k");
    assert!(with(&mut app, |shell, _, _| shell.palette().is_none()));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "presenter") && is_on_screen(&mut app, "page"));
    let has_keyboard = with(&mut app, |shell, window, cx| {
        let page = shell.open_page().unwrap();
        page.read(cx).focus(cx).is_focused(window)
    });
    assert!(has_keyboard);
}

/// From the palette and with the mouse. Pressing a link or selecting words isn't "Next".
#[gpui_kit::test]
fn mouse(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let link = json!({"type": "paragraph", "content": [{"type": "text", "text": "To the costs",
        "marks": [{"type": "link", "attrs": {"href": format!("{SITE}/wiki/spaces/HR/pages/3/Talk#Costs")}}]}]});
    let mut body = talk();
    body.insert(3, link);
    // So that the page itself can scroll.
    body.extend(long(60));
    put(&mut app, body, 2);
    go(&mut app, 3);
    press(&mut app, "secondary-k");
    type_text(&mut app, "present this page");
    press(&mut app, "enter");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "presenter"));
    let drag = |app: &mut TestApp, by: f32| {
        app.window(|window, cx| {
            let room = window.viewport_size();
            let at = point(px(8.), room.height / 2.);
            window.pointer_down(at, MouseButton::Left, cx);
            let to = at + point(px(by), px(0.));
            window.pointer_move(to, Some(MouseButton::Left), cx);
            window.pointer_up(to, MouseButton::Left, cx);
        });
        app.settle();
    };
    drag(&mut app, 0.);
    assert!(is_at(&mut app, "Part 1 of 4, Welcome"));
    drag(&mut app, 60.);
    assert!(is_at(&mut app, "Part 1 of 4, Welcome"));
    app.click("next-part");
    assert!(is_at(&mut app, "Part 2 of 4, Plan"));
    // A place in the same page is a part of it.
    click_label(&mut app, "To the costs");
    assert!(is_at(&mut app, "Part 3 of 4, Costs"));
    // Another page would open behind it, so the browser has it.
    follow(
        &mut app,
        &format!("{SITE}/wiki/spaces/HR/pages/2/Long"),
        How::Here,
    );
    let url = app.cx.opened_url();
    assert!(url.is_some_and(|it| it.contains("/pages/2/")));
    assert!(is_at(&mut app, "Part 3 of 4, Costs"));
    app.click("stop-presenting");
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "presenter"));
    // It goes to what was shown.
    assert!(on_page(&mut app, |page, cx| page.place(cx).item_ix > 0));
}

#[gpui_kit::test]
fn part_that_is_too_long(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let body = [vec![heading("Long")], long(60), vec![heading("After")]].concat();
    present(&mut app, body);
    press(&mut app, "right");
    assert_eq!(place(&mut app), (1, 0.));
    let mut last = place(&mut app);
    let mut presses = 0;
    while !is_at(&mut app, "Part 2 of 2, After") {
        press(&mut app, "right");
        let now = place(&mut app);
        assert!(now > last, "{now:?} after {last:?}");
        (last, presses) = (now, presses + 1);
        assert!(presses < 60);
    }
    assert!(presses > 2);
    // The heading of the next part is at the top.
    assert_eq!(place(&mut app), (62, 0.));
    press(&mut app, "left");
    assert_eq!(place(&mut app), (1, 0.));
    // Back in the same part, first to its start.
    press(&mut app, "right");
    assert!(place(&mut app) > (1, 0.) && is_at(&mut app, "Part 1 of 2, Long"));
    press(&mut app, "left");
    assert!(place(&mut app) == (1, 0.) && is_at(&mut app, "Part 1 of 2, Long"));
}

#[gpui_kit::test]
fn page_changes_meanwhile(cx: &mut TestAppContext) {
    let mut app = open(cx);
    put(&mut app, [talk(), long(60)].concat(), 2);
    go(&mut app, 3);
    // Someone who reads there has to ask for a new version, and the people in the room can't.
    page_down(&mut app);
    assert!(on_page(&mut app, |page, cx| page.place(cx).item_ix > 0));
    press(&mut app, KEY);
    settle(&mut app);
    press(&mut app, "right right right");
    assert!(is_at(&mut app, "Part 3 of 4, Costs"));
    let more = [vec![heading("New"), line("Someone wrote this")], talk()].concat();
    put(&mut app, more, 3);
    assert!(is_at(&mut app, "Part 3 of 4, Costs"));
    assert_eq!(place(&mut app).0, 6);
    assert_eq!(lit(&mut app), Some(5..7));
    // Without it, something else is in its place.
    put(&mut app, vec![heading("Only")], 4);
    assert!(is_at(&mut app, "Part 1 of 1, Only"));
    // Nothing of a page that someone may not see any more stays.
    says(&mut app, WikiEvent::Gone(vec![3]));
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "presenter"));
}

/// Leaving full screen to take the window to another screen changes nothing else.
#[gpui_kit::test]
fn two_screens(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let is_full = |app: &mut TestApp| app.window(|window, _| window.is_fullscreen());
    present(&mut app, talk());
    assert!(is_full(&mut app));
    press(&mut app, "right right");
    app.click("present-full");
    app.cx
        .simulate_window_resize(app.handle, size(px(720.), px(640.)));
    assert!(!is_full(&mut app) && is_at(&mut app, "Part 2 of 4, Plan"));
    assert_eq!(place(&mut app).0, 2);
    app.click("present-full");
    assert!(is_full(&mut app));
    press(&mut app, "escape");
    settle(&mut app);
    assert!(!is_full(&mut app));

    // Who had it full already keeps that.
    with(&mut app, |_, window, _| window.toggle_fullscreen());
    press(&mut app, KEY);
    settle(&mut app);
    press(&mut app, "escape");
    settle(&mut app);
    assert!(is_full(&mut app) && !is_on_screen(&mut app, "presenter"));
}

/// The theme is for the presentation only, and who only looked keeps the place in the page.
#[gpui_kit::test]
fn as_it_was(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let is_dark = |app: &mut TestApp| app.window(|_, cx| cx.theme().mode.is_dark());
    let usual = is_dark(&mut app);
    go(&mut app, 2);
    page_down(&mut app);
    let was = top(&mut app);
    assert_ne!(was, "");
    press(&mut app, KEY);
    settle(&mut app);
    app.click("present-theme");
    assert_ne!(is_dark(&mut app), usual);
    assert!(!is_on_screen(&mut app, "qr-code"));
    app.click("show-code");
    assert!(is_on_screen(&mut app, "qr-code"));
    app.wait(Duration::from_secs(2));
    press(&mut app, "escape");
    settle(&mut app);
    assert_eq!(is_dark(&mut app), usual);
    assert_eq!(top(&mut app), was);
}

#[gpui_kit::test]
fn spoken(cx: &mut TestAppContext) {
    let mut app = open(cx);
    present(&mut app, talk());
    assert!(has_label(&mut app, "Presenting Talk"));
    press(&mut app, "right right");
    assert!(is_at(&mut app, "Part 2 of 4, Plan"));
    assert!(has_label(&mut app, "Previous") && has_label(&mut app, "Next"));
    // The keyboard is in the text, where a screen reader reads on.
    let is_in_text = with(&mut app, |shell, window, cx| {
        let presenter = shell.presenting.as_ref().unwrap().read(cx);
        presenter.reader.focus_handle(cx).is_focused(window)
    });
    assert!(is_in_text);
}

#[gpui_kit::test]
fn nothing_to_present(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // It has a title and no words.
    go(&mut app, 1);
    press(&mut app, KEY);
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "presenter"));
}

/// Its buttons let a click through, and what they change has to stay in view.
#[gpui_kit::test]
fn press_in_a_macro(cx: &mut TestAppContext) {
    let mut app = open(cx);
    // Jirst doesn't know this one, so it shows with a button.
    let makro = json!({"type": "extension", "attrs": {
        "extensionType": "com.atlassian.confluence.macro.core",
        "extensionKey": "of-an-app",
        "parameters": {"macroParams": {}, "macroMetadata": {"title": "Of an app"}}}});
    let body = vec![
        heading("A"),
        makro,
        line("Below it"),
        heading("B"),
        heading("C"),
    ];
    present(&mut app, body);
    press(&mut app, "right");
    assert!(is_at(&mut app, "Part 1 of 3, A"));
    click_label(&mut app, "Open in browser: Of an app");
    assert!(app.cx.opened_url().is_some());
    assert!(is_at(&mut app, "Part 1 of 3, A"));
    // The next press is a plain one again.
    let lines = with(&mut app, |shell, _, cx| {
        let presenter = shell.presenting.as_ref().unwrap().read(cx);
        presenter.reader.read(cx).lines_in_view()
    });
    let at = lines.into_iter().find(|it| it.0 == "Below it").unwrap().1;
    app.window(|window, cx| {
        window.pointer_down(at.center(), MouseButton::Left, cx);
        window.pointer_up(at.center(), MouseButton::Left, cx);
    });
    assert!(is_at(&mut app, "Part 2 of 3, B"));
}

#[gpui_kit::test]
fn part_is_moved(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let costs = || vec![heading("Costs"), line("What it takes")];
    let rest = || [vec![heading("Plan")], long(60)].concat();
    present(&mut app, [rest(), costs()].concat());
    press(&mut app, "end");
    assert!(is_at(&mut app, "Part 2 of 2, Costs"));
    put(&mut app, [costs(), rest()].concat(), 3);
    assert!(is_at(&mut app, "Part 1 of 2, Costs"));
    assert_eq!((place(&mut app).0, lit(&mut app)), (1, Some(0..2)));
}

/// Something in the text has the keyboard, and the keys still go from part to part.
#[gpui_kit::test]
fn keyboard_on_a_link(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let link = json!({"type": "paragraph", "content": [{"type": "text", "text": "Elsewhere",
        "marks": [{"type": "link", "attrs": {"href": "https://elsewhere.example/page"}}]}]});
    let mut body = talk();
    body.insert(2, link);
    present(&mut app, body);
    press(&mut app, "right right");
    press(&mut app, "tab");
    let is_on_text = with(&mut app, |shell, window, cx| {
        let presenter = shell.presenting.as_ref().unwrap().read(cx);
        presenter.focus(cx).is_focused(window)
    });
    assert!(!is_on_text);
    press(&mut app, "down");
    assert!(is_at(&mut app, "Part 3 of 4, Costs"));
    press(&mut app, "home");
    assert!(is_at(&mut app, "Start of the page"));
    assert_eq!(place(&mut app), (0, 0.));
}

/// A live doc opens in its editor, which goes to what was shown too.
#[gpui_kit::test]
fn live_doc(cx: &mut TestAppContext) {
    let mut app = open(cx);
    let body = [long(40), vec![heading("Far")], long(60)].concat();
    wiki(&mut app, |store| {
        let mut doc = content(5, "Notes");
        doc.live = true;
        doc.operations = Some(vec!["read".into(), "update".into()]);
        store.put_content(&[doc]).unwrap();
        store.put_text(5, &text("Notes", body, 1)).unwrap();
    });
    go(&mut app, 5);
    app.peek(|_, _| {});
    settle(&mut app);
    assert!(on_page(&mut app, |page, _| page.editor.is_some()));
    press(&mut app, KEY);
    settle(&mut app);
    press(&mut app, "end");
    assert!(is_at(&mut app, "Part 2 of 2, Far"));
    press(&mut app, "escape");
    settle(&mut app);
    let first = on_page(&mut app, |page, cx| {
        let editor = page.editor.as_ref().unwrap().read(cx);
        editor.text.read(cx).place().map(|it| it.0)
    });
    assert_eq!(first, Some(40));
}

/// A new page gets its real id, and only then it has an address.
#[gpui_kit::test]
fn code_of_a_new_page(cx: &mut TestAppContext) {
    let mut app = open(cx);
    present(&mut app, talk());
    let code = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            shell.presenting.as_ref().unwrap().read(cx).code.clone()
        })
    };
    let was = code(&mut app);
    on_page(&mut app, |page, cx| page.is_made(4, cx));
    settle(&mut app);
    assert!(code(&mut app).is_some() && code(&mut app) != was);
}
