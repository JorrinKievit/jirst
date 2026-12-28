mod pages;
mod tables;

use std::sync::{Arc, Mutex};

use gpui_kit::{
    AnyWindowHandle, AppContext, ClipboardEntry, ClipboardItem, ClipboardString, FileDropEvent,
    Modifiers, PlatformInput, TestAppContext, VisualTestContext,
    base::Root,
    size,
    test::{ClickOptions, TestEventExt, TestInput, TestQueryExt, TestWindowExt},
};
use jirst_core::{api::ApiError, editor::ATOM, edits::Person};
use serde_json::json;

use super::*;
use crate::{gallery::Gallery, panel::rich_text, theme};

/// The page of the gallery with the editor.
struct Page<'a> {
    cx: &'a mut TestAppContext,
    window: AnyWindowHandle,
    gallery: Entity<Gallery>,
    /// What the editor said, except that something changed.
    said: Rc<RefCell<Vec<RichTextEvent>>>,
    /// For the next document.
    people: Option<Mentionable>,
    /// The next document is a page of Confluence.
    page: bool,
}

fn paragraph(text: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
}

fn item(text: &str) -> Value {
    json!({"type": "listItem", "content": [paragraph(text)]})
}

fn cell(content: Value) -> Value {
    json!({"type": "tableCell", "attrs": {}, "content": content})
}

/// What there is, without the ids that Jirst makes up.
fn short(node: &Value) -> String {
    let inside = node["content"].as_array().into_iter().flatten();
    let inside: Vec<String> = inside.map(short).collect();
    let attrs = &node["attrs"];
    match node["type"].as_str().unwrap_or_default() {
        "text" => {
            let marks = node["marks"].as_array().into_iter().flatten();
            let marks = marks.map(|mark| match mark["type"].as_str().unwrap() {
                "link" => format!("link={}", mark["attrs"]["href"].as_str().unwrap()),
                "textColor" | "backgroundColor" => mark["attrs"]["color"].as_str().unwrap().into(),
                "subsup" => mark["attrs"]["type"].as_str().unwrap().into(),
                name => name.to_string(),
            });
            let marks: Vec<String> = marks.collect();
            let text = node["text"].as_str().unwrap();
            match marks.is_empty() {
                true => text.into(),
                false => format!("<{} {text}>", marks.join(" ")),
            }
        }
        "doc" => inside.join(" | "),
        "paragraph" => inside.concat(),
        "hardBreak" => "/".into(),
        "date" => "<date>".into(),
        "status" => format!("<{} {}>", attrs["color"], attrs["text"]).replace('"', ""),
        "emoji" => attrs["text"].as_str().unwrap_or(":?:").into(),
        "inlineCard" => format!("<card {}>", attrs["url"].as_str().unwrap()),
        "heading" => format!("h{}({})", attrs["level"], inside.concat()),
        name => format!("{name}({})", inside.join(", ")),
    }
}

impl<'a> Page<'a> {
    /// With the document that the gallery shows.
    fn everything(cx: &'a mut TestAppContext) -> Page<'a> {
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::init(cx);
            init(cx);
        });
        let mut gallery = None;
        let window = cx.open_window(size(px(1000.), px(800.)), |window, cx| {
            let view = cx.new(|cx| {
                let mut gallery = Gallery::new(window, cx);
                gallery.show_editor();
                gallery
            });
            gallery = Some(view.clone());
            Root::new(view, window, cx)
        });
        let gallery = gallery.unwrap();
        Page {
            cx,
            window: window.into(),
            gallery,
            said: Rc::default(),
            people: None,
            page: false,
        }
    }

    /// With these blocks, and the caret at the start.
    fn new(cx: &'a mut TestAppContext, content: Value) -> Page<'a> {
        let mut page = Page::everything(cx);
        page.show(content);
        page
    }

    fn show(&mut self, content: Value) {
        let document = json!({"type": "doc", "version": 1, "content": content});
        let gallery = self.gallery.clone();
        let (said, people, page) = (self.said.clone(), self.people.clone(), self.page);
        self.window(|window, cx| {
            let about = About {
                name: "Description".into(),
                people,
                page,
                ..About::default()
            };
            let editor = cx.new(|cx| RichText::new(Some(&document), about, window, cx));
            editor.focus_handle(cx).focus(window, cx);
            cx.subscribe(&editor, move |_, event, _| {
                if *event != RichTextEvent::Changed {
                    said.borrow_mut().push(event.clone());
                }
            })
            .detach();
            gallery.update(cx, |gallery, cx| {
                gallery.editor = editor;
                cx.notify();
            });
        });
        self.window(|_, _| ());
    }

    fn window<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let act = |_, window: &mut Window, cx: &mut App| {
            // The second one has the popup and scroll position that the first one asked for.
            window.render_frame(cx);
            window.render_frame(cx);
            act(window, cx)
        };
        let result = self.cx.update_window(self.window, act).unwrap();
        self.cx.run_until_parked();
        result
    }

    fn editor(&mut self) -> Entity<RichText> {
        self.gallery.read_with(self.cx, |it, _| it.editor.clone())
    }

    fn read<R>(&mut self, read: impl FnOnce(&RichText) -> R) -> R {
        let editor = self.editor();
        self.window(|_, cx| read(editor.read(cx)))
    }

    fn press(&mut self, keys: &str) {
        for key in keys.split(' ') {
            self.window(|window, cx| window.press(key, cx));
        }
    }

    fn write(&mut self, text: &str) {
        let editor = self.editor();
        // One letter at a time, as a keyboard does.
        for letter in text.chars() {
            self.window(|window, cx| {
                let handler = ElementInputHandler::new(Bounds::default(), editor.clone());
                TestInput::new(handler, window).commit_text(&letter.to_string(), cx);
            });
        }
    }

    fn shown(&mut self) -> String {
        let document = self.read(|it| it.document());
        document.map(|it| short(&it)).unwrap_or_default()
    }

    /// The text at this place in the document.
    fn key(&mut self, leaf: usize) -> u64 {
        self.read(|it| {
            let mut leaves = Vec::new();
            add_leaves(it.editor.nodes(), &mut leaves);
            leaves[leaf].key()
        })
    }

    fn spot(&mut self, leaf: usize, at: usize) -> Spot {
        let text = self.key(leaf);
        Spot { text, at }
    }

    /// Where a place in the text is on screen.
    fn at(&mut self, leaf: usize, at: usize) -> Point<Pixels> {
        let spot = self.spot(leaf, at);
        let caret = self.read(|it| it.caret_bounds(spot, false));
        caret.expect("drawn").center()
    }

    fn click(&mut self, leaf: usize, at: usize, times: usize, modifiers: Modifiers) {
        let to = self.at(leaf, at);
        self.window(|window, cx| {
            let editor = window.find("editor").bounds();
            let options = ClickOptions::new().with_offset(to - editor.origin);
            let options = options.with_count(times).with_modifiers(modifiers);
            window.click_with_options("editor", options, cx);
        });
        self.window(|_, _| ());
    }

    fn put(&mut self, from: (usize, usize), to: (usize, usize)) {
        let (anchor, head) = (self.spot(from.0, from.1), self.spot(to.0, to.1));
        let editor = self.editor();
        self.window(|window, cx| {
            editor.update(cx, |it, cx| it.select(anchor, head, false, window, cx));
        });
    }

    /// The selection, as places in the document.
    fn selection(&mut self) -> ((usize, usize), (usize, usize)) {
        self.read(|it| {
            let mut leaves = Vec::new();
            add_leaves(it.editor.nodes(), &mut leaves);
            let place = |spot: Spot| {
                let leaf = leaves.iter().position(|node| node.key() == spot.text);
                (leaf.unwrap(), spot.at)
            };
            let Selection { anchor, head } = it.editor.selection();
            (place(anchor), place(head))
        })
    }

    fn caret(&mut self) -> (usize, usize) {
        let (anchor, head) = self.selection();
        assert_eq!(anchor, head, "nothing is selected");
        head
    }

    fn left(&self) -> usize {
        let said = self.said.borrow();
        said.iter()
            .filter(|it| **it == RichTextEvent::Leave)
            .count()
    }

    fn has(&mut self, id: impl Into<gpui_kit::ElementId>) -> bool {
        self.window(|window, _| window.try_find(id).is_some())
    }

    fn press_button(&mut self, id: impl Into<gpui_kit::ElementId>) {
        self.window(|window, cx| window.click(id, cx));
        self.window(|_, _| ());
    }

    /// Presses the line with this name in the open menu or list.
    fn choose(&mut self, name: &str) {
        self.window(|window, cx| {
            let to = window.find_by_label(name).bounds().center();
            window.pointer_down(to, MouseButton::Left, cx);
            window.pointer_up(to, MouseButton::Left, cx);
        });
        self.window(|_, _| ());
    }

    fn offered(&mut self) -> Vec<String> {
        self.read(|it| {
            let all = it.suggest.iter().flat_map(|it| &it.choices);
            let name = |choice: &insert::Choice| match choice {
                insert::Choice::Insert(it) => it.name.to_string(),
                insert::Choice::Emoji(it) => it.as_str().to_string(),
                insert::Choice::Person(it) => it.name.clone(),
                insert::Choice::Macro(it) => it.about.name.to_string(),
                insert::Choice::Template(it) => it.name.clone(),
                insert::Choice::Day(name, _) => name.to_string(),
            };
            all.map(name).collect()
        })
    }
}

const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};

#[gpui_kit::test]
fn caret(cx: &mut TestAppContext) {
    let long = "word ".repeat(60);
    let content = json!([
        paragraph("one two three"),
        paragraph("a"),
        paragraph(&long),
        paragraph("last one")
    ]);
    let mut page = Page::new(cx, content);

    page.click(0, 5, 1, NONE);
    assert_eq!(page.caret(), (0, 5));
    page.click(0, 5, 2, NONE);
    assert_eq!(page.selection(), ((0, 4), (0, 7)));
    page.click(0, 5, 3, NONE);
    assert_eq!(page.selection(), ((0, 0), (0, 13)));
    page.click(0, 2, 1, NONE);
    page.click(1, 1, 1, SHIFT);
    assert_eq!(page.selection(), ((0, 2), (1, 1)));

    let (from, to) = (page.at(0, 3), page.at(3, 4));
    page.window(|window, cx| window.drag(from, to, cx));
    assert_eq!(page.selection(), ((0, 3), (3, 4)));
    page.press("left");
    assert_eq!(page.caret(), (0, 3), "to the start of what was selected");
    page.press("right right");
    assert_eq!(page.caret(), (0, 5));
    page.press("shift-right");
    assert_eq!(page.selection(), ((0, 5), (0, 6)));
    page.press("home");
    assert_eq!(page.caret(), (0, 0));
    page.press("end right");
    assert_eq!(page.caret(), (1, 0), "on to the next block");

    let (word, home, end) = match cfg!(target_os = "macos") {
        true => ("alt-right", "cmd-up", "cmd-down"),
        false => ("ctrl-right", "ctrl-home", "ctrl-end"),
    };
    page.press(home);
    page.press(word);
    assert_eq!(page.caret().0, 0);
    assert!([3, 4].contains(&page.caret().1));
    page.press(end);
    assert_eq!(page.caret(), (3, 8));

    // Over the short line, back to the same column.
    page.put((0, 10), (0, 10));
    page.press("down");
    assert_eq!(page.caret(), (1, 1));
    page.press("down");
    assert_eq!(page.caret(), (2, 10));
    page.press("up up");
    assert_eq!(page.caret(), (0, 10));

    // The end of a row that wraps, and the start of the next one, are the same place in the text.
    page.put((2, 0), (2, 0));
    let top = page.at(2, 0).y;
    page.press("end");
    let (_, wrap) = page.caret();
    assert!(wrap > 0 && wrap < long.len());
    let spot = page.spot(2, wrap);
    let both = page.read(|it| {
        assert!(it.upstream);
        [true, false].map(|upstream| it.caret_bounds(spot, upstream).unwrap())
    });
    assert!(both[0].top() < both[1].top() && both[0].left() > both[1].left());
    assert!(both[0].top() <= top);
    page.press("home");
    assert_eq!(page.caret(), (2, 0), "still in the first row");

    let many: Vec<Value> = (0..200).map(|it| paragraph(&it.to_string())).collect();
    page.show(json!(many));
    page.press("pagedown");
    let (down, _) = page.caret();
    assert!((5..60).contains(&down), "{down}");
    page.press("pagedown");
    let (further, _) = page.caret();
    assert!(further > down);
    let there = page.at(further, 0);
    let view = page.window(|window, _| window.find("editor").bounds());
    assert!(view.contains(&there), "scrolls along");
    page.press("pageup pageup pageup");
    assert_eq!(page.caret().0, 0);
    page.press(end);
    let there = page.at(199, 0);
    assert!(view.contains(&there));
    let before = page.at(190, 0);
    page.put((195, 3), (195, 3));
    page.press("enter");
    assert_eq!(page.caret(), (196, 0));
    assert_eq!(page.at(190, 0), before, "the text stays where it is");
}

#[gpui_kit::test]
fn every_shortcut(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([paragraph("text")]));
    let marks = [
        ("Bold", "<strong text>"),
        ("Italic", "<em text>"),
        ("Underline", "<underline text>"),
        ("Strikethrough", "<strike text>"),
        ("Code", "<code text>"),
    ];
    let blocks = [
        ("Numbered list", "orderedList(listItem(text))"),
        ("Bullet list", "bulletList(listItem(text))"),
        ("Quote", "blockquote(text)"),
    ];
    let mut tried = Vec::new();
    let two = |text: &str| {
        let row = json!({"type": "tableRow", "content": [
            cell(json!([paragraph(text)])), cell(json!([paragraph("b")]))]});
        let other = json!({"type": "tableRow", "content": [
            cell(json!([paragraph("c")])), cell(json!([paragraph("d")]))]});
        json!([{"type": "table", "attrs": {}, "content": [row, other]}])
    };
    let mut key = |name: &'static str| {
        tried.push(name);
        let row = SHORTCUTS.iter().find(|(it, ..)| *it == name).unwrap();
        row.1
    };
    for (name, after) in marks.into_iter().chain(blocks) {
        page.show(json!([paragraph("text")]));
        page.put((0, 0), (0, 4));
        page.press(key(name));
        assert_eq!(page.shown(), after, "{name}");
    }

    page.show(json!([{"type": "bulletList", "content": [item("one"), item("two")]}]));
    page.put((1, 0), (1, 0));
    page.press(key("Indent list items"));
    let nested = "bulletList(listItem(one, bulletList(listItem(two))))";
    assert_eq!(page.shown(), nested);
    page.press(key("Outdent list items"));
    assert_eq!(page.shown(), "bulletList(listItem(one), listItem(two))");
    page.press(key("Undo"));
    assert_eq!(page.shown(), nested);
    page.press(key("Redo"));
    assert_eq!(page.shown(), "bulletList(listItem(one), listItem(two))");

    page.show(json!([paragraph("text")]));
    page.put((0, 4), (0, 4));
    page.press(key("Divider"));
    assert!(page.shown().starts_with("text | rule()"));
    page.show(json!([{"type": "paragraph", "content": [
        {"type": "text", "text": "text", "marks": [{"type": "strong"}, {"type": "em"}]}]}]));
    page.put((0, 0), (0, 4));
    page.press(key("Clear formatting"));
    assert_eq!(page.shown(), "text");
    page.press(key("Link"));
    assert!(page.has("popup"));
    page.press("escape");

    page.put((0, 4), (0, 4));
    let copied = gpui_kit::ClipboardItem::new_string("**not bold**".into());
    page.cx.write_to_clipboard(copied);
    page.press(key("Paste plain text"));
    assert_eq!(page.shown(), "text**not bold**");

    page.show(json!([paragraph("text")]));
    page.press(key("Table"));
    assert_eq!(page.shown().matches("tableRow").count(), 3);
    // Row by row, and then its cells.
    for (name, after) in [
        ("Insert row above", " , a b, c d"),
        ("Insert row below", "a b,  , c d"),
        ("Insert column left", " a b,  c d"),
        ("Insert column right", "a  b, c  d"),
        ("Move row down", "c d, a b"),
        ("Move column right", "b a, d c"),
    ] {
        page.show(two("a"));
        page.press(key(name));
        assert_eq!(page.rows().join(", "), after, "{name}");
    }
    for (name, after) in [
        ("Move row up", "c d, a b"),
        ("Move column left", "b a, d c"),
    ] {
        page.show(two("a"));
        page.put((3, 0), (3, 0));
        page.press(key(name));
        assert_eq!(page.rows().join(", "), after, "{name}");
    }
    page.press(key("Menu of a cell"));
    page.press("down enter");
    assert_eq!(page.rows().join(", "), "b a,  , d c");
    for (name, ..) in SHORTCUTS {
        assert!(tried.contains(&name), "{name}");
    }
}

#[gpui_kit::test]
fn copy_and_paste(cx: &mut TestAppContext) {
    let mut page = Page::new(
        cx,
        json!([{"type": "heading", "attrs": {"level": 2}, "content": [
        {"type": "text", "text": "Boats", "marks": [{"type": "em"}]}]}, paragraph("")]),
    );
    page.press("secondary-a secondary-c secondary-x");
    assert_eq!(page.shown(), "h2()");
    page.press("secondary-v");
    assert!(
        page.shown().starts_with("h2(<em Boats>)"),
        "{}",
        page.shown()
    );
    page.press("secondary-z");
    assert_eq!(page.shown(), "h2()");
}

#[gpui_kit::test]
fn toolbar(cx: &mut TestAppContext) {
    let many: Vec<Value> = (0..100)
        .map(|it| paragraph(&format!("line {it}")))
        .collect();
    let mut page = Page::new(cx, json!(many));
    page.put((0, 0), (0, 4));
    let (marks, before) = page.read(|it| (it.editor.marks(), it.document()));
    assert!(!marks.bold && before.is_some());
    let is_on = |page: &mut Page| page.window(|window, _| window.find("bold").checked());
    assert_ne!(is_on(&mut page), Some(true));
    page.press_button("bold");
    assert!(page.read(|it| it.editor.marks().bold));
    assert_eq!(is_on(&mut page), Some(true));
    assert!(page.shown().starts_with("<strong line> 0 |"));
    page.press_button("bold");
    assert!(!page.read(|it| it.editor.marks().bold));
    page.press_button("numbers");
    assert!(page.shown().starts_with("orderedList(listItem(line 0))"));
    page.press_button("numbers");

    page.press_button("text-style");
    page.choose("Heading 3");
    assert!(page.shown().starts_with("h3(line 0) |"));
    page.press_button("text-colour");
    page.choose("Text: Red");
    assert!(
        page.shown().starts_with("h3(<#bf2600 line> 0) |"),
        "{}",
        &page.shown()[..60]
    );
    page.press_button("more-formatting");
    page.choose("Clear formatting");
    assert!(page.shown().contains("line 0"));
    assert!(!page.shown().contains("bf2600"));
    page.press_button("insert");
    page.choose("Status");
    page.press("secondary-a");
    page.window(|window, cx| window.input("Late", cx));
    page.press("enter");
    assert!(page.shown().contains("Late>"), "its input has the focus");
    page.press_button("insert");
    page.choose("Info panel");
    assert!(page.shown().contains("panel("), "{}", &page.shown()[..60]);

    let names = [
        "Text style: Normal text",
        "Bold",
        "Italic",
        "More formatting",
        "Colour of text and background",
        "Bullet list",
        "Numbered list",
        "Action item",
        "Link",
        "Emoji",
        "Insert",
    ];
    page.window(|window, _| {
        let toolbar = window.find("toolbar").bounds();
        for name in names {
            let button = window.find_by_label(name).bounds();
            assert!(toolbar.contains(&button.center()), "{name}");
        }
    });
    page.press(if cfg!(target_os = "macos") {
        "cmd-down"
    } else {
        "ctrl-end"
    });
    let (toolbar, editor) = page.window(|window, _| {
        (
            window.find("toolbar").bounds(),
            window.find("editor").bounds(),
        )
    });
    assert!(toolbar.bottom() <= editor.top() && toolbar.top() > px(0.));
    assert!(editor.contains(&page.at(99, 0)));
}

#[gpui_kit::test]
fn slash_menu(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([paragraph("")]));
    page.write("/");
    // Macros and files are for pages, variables and instructions for templates, there is nobody to
    // mention here, and no work item to open in the browser.
    assert_eq!(page.offered().len(), insert::INSERTS.len() - 7);
    page.write("quo");
    assert_eq!(page.offered(), ["Quote"]);
    page.press("enter");
    page.write("so");
    assert_eq!(page.shown(), "blockquote(so)");

    page.show(json!([paragraph("see")]));
    page.put((0, 3), (0, 3));
    page.write(" /head");
    let first = page.offered();
    assert_eq!(first[..2], ["Heading 1", "Heading 2"]);
    page.press("down enter");
    assert_eq!(page.shown(), "h2(see )");

    page.show(json!([paragraph("")]));
    page.write("/inf");
    page.press("escape");
    assert!(!page.has("suggestions"));
    page.write("o");
    assert!(!page.has("suggestions"), "stays closed");
    assert_eq!(page.shown(), "/info");
    page.write("x");
    page.press("backspace");
    assert!(!page.has("suggestions"), "also after a letter too many");

    page.show(json!([paragraph("and")]));
    page.put((0, 3), (0, 3));
    page.write("/or");
    assert!(!page.has("suggestions"));
    page.show(json!([{"type": "codeBlock", "content": [{"type": "text", "text": "a "}]}]));
    page.put((0, 2), (0, 2));
    page.write("/");
    assert!(!page.has("suggestions"));

    page.show(json!([paragraph("see /usr")]));
    page.put((0, 8), (0, 8));
    page.write(" :smi");
    assert!(
        page.has("suggestions"),
        "a path before it is in the way of nothing"
    );

    // Everything in the list does something, also with the mouse.
    page.people = Some(jira(&[kim()], &Arc::default()));
    use insert::Adds::{Files, FilesOfPage, Instruction, Macros, Synced, Variable};
    let all = insert::INSERTS.iter();
    let elsewhere = |it: &&insert::Insert| {
        // Those two are only in a template.
        let of_template = matches!(it.adds, Variable | Instruction);
        of_template || matches!(it.adds, Synced | Files | FilesOfPage | Macros)
    };
    for insert in all.filter(|it| !elsewhere(it)) {
        page.show(json!([paragraph("")]));
        page.write("/");
        let before = page.shown();
        page.write(&insert.name.to_lowercase());
        let index = page.offered().iter().position(|it| it == insert.name);
        page.press_button(("suggestion", index.unwrap()));
        assert_ne!(page.shown(), before, "{}", insert.name);
    }
}

#[gpui_kit::test]
fn emoji(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([paragraph("")]));
    page.write("10:30");
    assert!(!page.has("suggestions"));
    page.write(" :");
    assert!(!page.has("suggestions"), "a colon is mostly just a colon");
    page.write("smi");
    let first = page.offered();
    assert!(
        first.contains(&"😄".to_string()) && first.len() <= 20,
        "{first:?}"
    );
    let index = first.iter().position(|it| it == "😄").unwrap();
    assert!(index > 0);
    for _ in 0..index {
        page.press("down");
    }
    page.press("enter");
    assert_eq!(page.shown(), "10:30 😄");
    page.write(" :heart");
    assert_eq!(page.offered()[0], "❤️", "the exact name comes first");
    for _ in "heart".chars() {
        page.press("backspace");
    }
    page.write("smi");
    assert_eq!(page.offered()[0], "😄", "used last");
    page.press("escape");
    page.show(json!([paragraph("so")]));
    page.put((0, 2), (0, 2));
    page.press_button("emoji");
    assert_eq!(page.offered()[0], "😄");
    page.press("enter");
    assert_eq!(page.shown(), "so 😄");
}

#[gpui_kit::test]
fn tables(cx: &mut TestAppContext) {
    let list = json!([{"type": "bulletList", "content": [item("x"), item("y")]}]);
    let tall =
        json!({"type": "tableCell", "attrs": {"rowspan": 2}, "content": [paragraph("tall")]});
    let wide =
        json!({"type": "tableCell", "attrs": {"colspan": 2}, "content": [paragraph("wide")]});
    let table = json!([{"type": "table", "attrs": {}, "content": [
        {"type": "tableRow", "content": [tall, wide]},
        {"type": "tableRow", "content": [cell(list), cell(json!([paragraph("p"), paragraph("q")]))]},
        {"type": "tableRow", "content": [cell(json!([paragraph("1")])), cell(json!([paragraph("2")])),
            cell(json!([paragraph("3")]))]}]}]);
    let mut page = Page::new(cx, table);
    let (tall, wide) = (page.at(0, 0), page.at(1, 0));
    let (x, y, p, q) = (page.at(2, 0), page.at(3, 0), page.at(4, 0), page.at(5, 0));
    assert!(tall.x < wide.x && tall.y == wide.y);
    assert!(x.y > wide.y && y.y > x.y && x.y == p.y && q.y > p.y && p.x > x.x);
    let last = page.at(6, 0);
    assert!(last.y > q.y && last.x == tall.x);

    page.click(0, 4, 1, NONE);
    page.press("tab");
    assert_eq!(page.caret(), (1, 0));
    page.press("tab tab tab");
    assert_eq!(page.caret(), (6, 0));
    page.press("shift-tab");
    assert_eq!(page.caret(), (4, 0));
    page.press("tab tab tab");
    let before = page.shown().matches("tableRow").count();
    page.press("tab");
    assert_eq!(page.shown().matches("tableRow").count(), before + 1);
    assert_eq!(page.caret().0, 9);

    let options = |page: &mut Page| {
        let (leaf, _) = page.caret();
        let key = page.key(leaf);
        let cell = page.read(|it| {
            let around = it.around();
            assert_eq!(around.last().unwrap().key(), key);
            around[around.len() - 2].key()
        });
        page.press_button(("cell-menu", cell));
    };
    for (name, change) in [
        ("Insert row above", (5, 3)),
        ("Delete row", (4, 3)),
        ("Insert row below", (5, 3)),
        ("Insert column left", (5, 4)),
        ("Delete column", (5, 3)),
        ("Insert column right", (5, 4)),
    ] {
        options(&mut page);
        page.choose(name);
        let grid = page.read(|it| match &it.editor.nodes()[0] {
            Node::Holder(it) => jirst_core::editor::Grid::of(it),
            _ => panic!("no table"),
        });
        assert_eq!((grid.rows, grid.columns), change, "{name}");
    }
    // The same without a mouse.
    page.write("/delete col");
    assert_eq!(page.offered(), ["Delete column"]);
    page.press("escape");
    for _ in "/delete col".chars() {
        page.press("backspace");
    }
    page.press("left right");
    options(&mut page);
    page.choose("Header row");
    assert!(page.shown().contains("tableHeader("));
    options(&mut page);
    page.choose("Header column");
    options(&mut page);
    page.choose("Delete table");
    assert_eq!(page.shown(), "");

    // Twenty columns don't fit.
    let cells: Vec<Value> = (0..20)
        .map(|it| cell(json!([paragraph(&it.to_string())])))
        .collect();
    page.show(json!([{"type": "table", "attrs": {}, "content": [
        {"type": "tableRow", "content": cells}]}, paragraph("below")]));
    let below = page.at(20, 0);
    let view = page.window(|window, _| window.find("editor").bounds());
    assert!(page.at(19, 0).x > view.right());
    page.press("tab ".repeat(19).trim());
    assert_eq!(page.caret().0, 19);
    assert!(view.contains(&page.at(19, 0)), "scrolls to the caret");
    assert_eq!(page.at(20, 0), below, "the rest stays");
}

#[gpui_kit::test]
fn date_and_status(cx: &mut TestAppContext) {
    let mut page = Page::new(
        cx,
        json!([{"type": "paragraph", "content": [
        {"type": "text", "text": "on "},
        {"type": "date", "attrs": {"timestamp": "1766534400000"}},
        {"type": "text", "text": " "},
        {"type": "status", "attrs": {"text": "Ready", "color": "green", "localId": "s"}}]}]),
    );
    let day = |page: &mut Page| {
        let document = page.read(|it| it.document()).unwrap();
        document["content"][0]["content"][1]["attrs"]["timestamp"].clone()
    };
    let half = |page: &mut Page, at: usize| {
        let (from, to) = (page.at(0, at), page.at(0, at + ATOM.len_utf8()));
        point((from.x + to.x) / 2., from.y)
    };
    let press = |page: &mut Page, to: Point<Pixels>| {
        page.window(|window, cx| {
            window.pointer_down(to, MouseButton::Left, cx);
            window.pointer_up(to, MouseButton::Left, cx);
        });
        page.window(|_, _| ());
    };
    let date = half(&mut page, 3);
    press(&mut page, date);
    assert!(page.has("popup"));
    page.press("escape");
    assert!(!page.has("popup"));
    assert_eq!(day(&mut page), "1766534400000");
    // With the keyboard: select it, and press Enter.
    page.put((0, 3), (0, 3));
    page.press("shift-right enter");
    assert!(page.has("popup"));
    page.choose("2025-12-26");
    assert!(!page.has("popup"));
    assert_eq!(day(&mut page), "1766707200000");
    // And another day with only the keyboard.
    page.put((0, 3), (0, 3));
    page.press("shift-right enter");
    page.press("right enter");
    assert!(!page.has("popup"));
    assert_eq!(day(&mut page), "1766793600000");

    let status = half(&mut page, 3 + ATOM.len_utf8() + 1);
    press(&mut page, status);
    page.press("secondary-a");
    page.window(|window, cx| window.input("Waiting", cx));
    page.press("enter");
    assert!(!page.has("popup"));
    assert!(
        page.shown().ends_with("<green Waiting>"),
        "{}",
        page.shown()
    );
    press(&mut page, status);
    page.press_button("Red");
    assert!(page.shown().ends_with("<red Waiting>"), "{}", page.shown());
    let focused = page.editor();
    assert!(page.window(|window, cx| focused.focus_handle(cx).is_focused(window)));
    page.write("!");
    assert!(page.shown().ends_with("<red Waiting>!"));

    // Tab stays in the popup, and what was typed counts after a click in the text.
    press(&mut page, status);
    page.press("shift-tab");
    let editor = page.editor();
    let in_popup = |page: &mut Page| {
        page.window(|window, cx| {
            let it = editor.read(cx);
            it.popup_focus.contains_focused(window, cx) && !it.focus.is_focused(window)
        })
    };
    assert!(in_popup(&mut page));
    page.press("tab tab tab tab tab tab tab tab secondary-a");
    assert!(in_popup(&mut page));
    page.window(|window, cx| window.input("Paused", cx));
    page.click(0, 0, 1, NONE);
    assert!(!page.has("popup"));
    page.put((0, 0), (0, 0));
    page.write("seen ");
    assert!(
        page.shown().starts_with("seen on <date> <red Paused>!"),
        "{}",
        page.shown()
    );
}

#[gpui_kit::test]
fn links(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([paragraph("our site is new")]));
    page.put((0, 4), (0, 8));
    page.press("secondary-shift-k");
    page.window(|window, cx| window.input("javascript:alert(1)", cx));
    page.press("enter");
    assert!(page.has("link-error"));
    assert_eq!(page.shown(), "our site is new");
    page.press("secondary-a");
    page.window(|window, cx| window.input("https://example.com/a", cx));
    assert!(!page.has("link-error"));
    page.press("enter");
    assert_eq!(page.shown(), "our <link=https://example.com/a site> is new");
    assert!(!page.has("popup"));

    page.click(0, 6, 1, NONE);
    assert_eq!(page.caret(), (0, 6));
    assert!(page.has("address"));
    page.press_button("open-link");
    assert_eq!(
        page.cx.opened_url().as_deref(),
        Some("https://example.com/a")
    );
    page.press_button("change-link");
    page.press("secondary-a");
    page.window(|window, cx| window.input("https://example.com/b", cx));
    page.press("enter");
    assert_eq!(page.shown(), "our <link=https://example.com/b site> is new");
    page.click(0, 6, 1, NONE);
    page.press_button("remove-link");
    assert_eq!(page.shown(), "our site is new");
    page.click(0, 12, 1, NONE);
    assert!(!page.has("popup"));

    // It's about the link that was clicked, wherever the caret is.
    let link = |text: &str, to: &str| {
        let marks = json!([{"type": "link", "attrs": {"href": format!("https://{to}.com")}}]);
        json!({"type": "text", "text": text, "marks": marks})
    };
    let date = json!({"type": "date", "attrs": {"timestamp": "1766534400000"}});
    page.show(
        json!([{"type": "paragraph", "content": [link("one", "a"), date, link("two", "b")]}]),
    );
    page.click(0, 3, 1, NONE);
    page.press("escape");
    let (end, before) = (page.at(0, 3), page.at(0, 2));
    page.window(|window, cx| {
        let to = point(end.x - (end.x - before.x) / 4., end.y);
        window.pointer_down(to, MouseButton::Left, cx);
        window.pointer_up(to, MouseButton::Left, cx);
    });
    assert_eq!(page.caret(), (0, 3), "next to the date");
    page.press_button("remove-link");
    assert_eq!(page.shown(), "one<date><link=https://b.com two>");

    page.show(json!([{"type": "paragraph", "content": [link("one", "a"), link("two", "b")]}]));
    page.click(0, 1, 1, NONE);
    assert!(page.has("popup"));
    page.press("end");
    assert!(!page.has("popup"), "gone with the caret");
    page.click(0, 1, 1, NONE);
    page.press("escape");
    assert!(!page.has("popup"));
    assert_eq!(page.left(), 0, "only the popup closes");
    page.press("escape");
    assert_eq!(page.left(), 1);
    page.press("secondary-shift-k secondary-a");
    page.window(|window, cx| window.input("example.com/x", cx));
    page.press("enter");
    let both = "<link=https://example.com/x one><link=https://b.com two>";
    assert_eq!(page.shown(), both, "without https:// is fine");

    // A card that is selected opens with Enter, and its buttons take the keyboard. In a list Tab
    // would move the item.
    let card = json!({"type": "inlineCard", "attrs": {"url": "https://a.com"}});
    page.show(json!([{"type": "bulletList", "content": [
        item("first"),
        {"type": "listItem", "content": [{"type": "paragraph", "content": [card]}]}]}]));
    let before = page.shown();
    page.put((1, 0), (1, ATOM.len_utf8()));
    page.press("enter tab tab");
    assert!(page.has("popup"));
    assert_eq!(page.shown(), before);
    page.press("enter");
    assert!(!page.has("popup"));
    assert_ne!(page.shown(), before, "the third button removes it");
}

#[gpui_kit::test]
fn whole_blocks(cx: &mut TestAppContext) {
    let mut page = Page::new(
        cx,
        json!([paragraph("above"),
        {"type": "extension", "attrs": {"extensionType": "a", "extensionKey": "chart",
            "parameters": {"macroMetadata": {"title": "Burn-up"}}}},
        {"type": "somethingNew", "attrs": {}}, paragraph("below")]),
    );
    page.window(|window, _| {
        window.find_by_label("Add-on: Burn-up");
        window.find_by_label("Jirst can't edit this yet");
    });
    let chart = page.key(1);
    page.press_button(("whole", chart));
    assert_eq!(page.selection(), ((1, 0), (1, 1)));
    page.press("delete");
    assert!(!page.shown().contains("extension"), "{}", page.shown());
    assert!(page.shown().contains("somethingNew()"));
}

/// Columns with nothing to show in them would have no height, so nobody could see or press them.
#[gpui_kit::test]
fn columns_without_blocks(cx: &mut TestAppContext) {
    let columns = json!({"type": "layoutSection", "content": [
        {"type": "layoutColumn", "attrs": {"width": 100}, "content": []}]});
    let mut page = Page::new(cx, json!([paragraph("above"), columns]));
    page.window(|window, _| drop(window.find_by_label("Columns")));
}

/// You can type in columns and in a macro with a body, and get out of them with the arrows.
#[gpui_kit::test]
fn columns_and_macros(cx: &mut TestAppContext) {
    let column = |text: &str| json!({"type": "layoutColumn", "attrs": {"width": 50}, "content": [paragraph(text)]});
    let columns = json!({"type": "layoutSection", "content": [column("one"), column("two")]});
    let excerpt = json!({"type": "bodiedExtension", "attrs": {"extensionType": "a",
        "extensionKey": "excerpt", "parameters": {"macroMetadata": {"title": "Excerpt"}}},
        "content": [paragraph("three")]});
    let mut page = Page::new(cx, json!([columns, excerpt]));
    page.window(|window, _| {
        for name in [
            "Columns",
            "Column 1 of 2",
            "Column 2 of 2",
            "Add-on: Excerpt",
        ] {
            window.find_by_label(name);
        }
    });
    page.put((0, 3), (0, 3));
    page.write("s");
    page.press("down");
    assert_eq!(page.caret().0, 1);
    page.press("down");
    assert_eq!(page.caret().0, 2);
    page.press("end");
    page.write("!");
    // Below the last block that has a frame comes a new line.
    page.press("down");
    page.write("out");
    let document = page.read(|it| it.document()).unwrap();
    let mut expected = json!([columns, excerpt, paragraph("out")]);
    expected[0]["content"][0]["content"][0]["content"][0]["text"] = "ones".into();
    expected[1]["content"][0]["content"][0]["text"] = "three!".into();
    assert!(jirst_core::adf::same(
        &json!({"content": document["content"]}),
        &json!({"content": expected})
    ));
}

#[gpui_kit::test]
fn macro_names(cx: &mut TestAppContext) {
    let named = |attrs: Value| {
        json!({"type": "bodiedExtension", "attrs": attrs,
        "content": [paragraph("a")]})
    };
    let page = json!([
        named(json!({"extensionType": "a", "extensionKey": "k", "text": "Page properties"})),
        named(json!({"extensionType": "a", "extensionKey": "key", "text": " "})),
        named(json!({"extensionType": "a", "extensionKey": ""})),
    ]);
    let mut page = Page::new(cx, page);
    page.window(|window, _| {
        for name in ["Add-on: Page properties", "Add-on: key", "Add-on"] {
            window.find_by_label(name);
        }
    });
}

/// Names that can be cut off are whole in a tooltip.
#[gpui_kit::test]
fn long_macro_names(cx: &mut TestAppContext) {
    let attrs = |title: &str| {
        json!({"extensionType": "a", "extensionKey": "k",
        "parameters": {"macroMetadata": {"title": title}}})
    };
    let page = |title: &str| {
        json!([{"type": "bodiedExtension", "attrs": attrs(title), "content": [paragraph("a")]},
            {"type": "extension", "attrs": attrs(title)}])
    };
    let mut page_with = Page::everything(cx);
    for (title, expected) in [("Everything about a page", true), ("Excerpt", false)] {
        page_with.show(page(title));
        let macro_key = page_with.read(|it| it.editor.nodes()[0].key());
        let whole_key = page_with.key(1);
        for id in [("macro-name", macro_key), ("whole", whole_key)] {
            page_with.window(|window, cx| window.hover(id, cx));
            page_with
                .cx
                .executor()
                .advance_clock(Duration::from_secs(1));
            page_with.cx.run_until_parked();
            let mut cx = VisualTestContext::from_window(page_with.window, page_with.cx);
            cx.simulate_accessibility_activation();
            page_with.window(|window, _| window.refresh());
            let tree = page_with.window(|window, _| window.debug_a11y_tree_json().expect("a tree"));
            let has = tree.to_string().to_lowercase().contains("\"tooltip\"");
            assert_eq!(has, expected, "{id:?} {title}");
        }
    }
}

/// The list only has blocks that can be where the caret is.
#[gpui_kit::test]
fn slash_menu_inside(cx: &mut TestAppContext) {
    let excerpt = json!({"type": "bodiedExtension", "attrs": {"extensionType": "a",
        "extensionKey": "excerpt"}, "content": [paragraph("")]});
    let table = json!({"type": "table", "content": [{"type": "tableRow", "content": [
        {"type": "tableCell", "attrs": {}, "content": [paragraph("")]}]}]});
    let mut page = Page::new(cx, json!([excerpt, table]));
    for (leaf, yes, no) in [(0, "Table", "Expand"), (1, "Expand", "Table")] {
        page.put((leaf, 0), (leaf, 0));
        page.write("/");
        let offered = page.offered();
        assert!(offered.iter().any(|it| it == yes), "{yes}: {offered:?}");
        assert!(!offered.iter().any(|it| it == no), "{no}: {offered:?}");
        page.press("backspace");
    }
}

/// A picture, a card and a synced block look as in the panel, but the editor has the mouse and the keys.
#[gpui_kit::test]
fn nothing_in_a_whole_block_opens(cx: &mut TestAppContext) {
    let picture = json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": {
        "type": "file", "id": "a", "alt": "Harbour.png", "width": 200, "height": 100}}]});
    let card = json!({"type": "blockCard", "attrs": {"url": "https://example.com"}});
    let shared = json!({"type": "bodiedSyncBlock", "attrs": {"resourceId": "s", "localId": "l"},
        "content": [{"type": "expand", "attrs": {"title": "More"},
            "content": [paragraph("hidden")]}]});
    let mut page = Page::new(cx, json!([paragraph("a"), picture, card, shared]));
    for leaf in 1..=3 {
        let key = page.key(leaf);
        let before = page.at(leaf, 0);
        page.press_button(("whole", key));
        assert_eq!(page.selection(), ((leaf, 0), (leaf, 1)));
        assert_eq!(page.at(leaf, 0), before);
    }
    assert_eq!(page.cx.opened_url(), None);
    page.press("escape");
    page.said.take();
    let picture = page.key(1);
    let on_picture = page.window(|window, _| window.find(("whole", picture)).bounds().center());
    drop_file(&mut page, on_picture);
    let file = RichTextEvent::Files(vec!["/b.png".into()]);
    assert_eq!(page.said.take(), [file]);
    // From the text, Tab goes to the next field and to nothing in here.
    let editor = page.editor();
    let focused = |page: &mut Page| {
        page.window(|window, cx| {
            let of_document = editor.focus_handle(cx).contains_focused(window, cx);
            let itself = editor.focus_handle(cx).is_focused(window);
            of_document && !itself
        })
    };
    page.put((0, 0), (0, 0));
    for _ in 0..4 {
        page.press("tab");
        assert!(!focused(&mut page));
    }
}

#[gpui_kit::test]
fn expands_and_tasks(cx: &mut TestAppContext) {
    let mut page = Page::new(
        cx,
        json!([
        {"type": "expand", "attrs": {"title": "More"}, "content": [paragraph("hidden")]},
        {"type": "taskList", "attrs": {"localId": "l"}, "content": [
            {"type": "taskItem", "attrs": {"localId": "t", "state": "TODO"}, "content": [
                {"type": "text", "text": "buy"}]}]}]),
    );
    page.put((1, 0), (1, 0));
    let (expand, task) = (page.read(|it| it.editor.nodes()[0].key()), page.key(1));
    page.press_button(("check", task));
    page.press("secondary-alt-enter secondary-alt-enter");
    let state = |page: &mut Page| {
        let document = page.read(|it| it.document()).unwrap();
        document["content"][1]["content"][0]["attrs"]["state"].clone()
    };
    assert_eq!(state(&mut page), "DONE");
    assert_eq!(page.caret(), (1, 0));
    page.press_button(("fold", expand));
    let hidden = page.spot(0, 0);
    assert!(page.read(|it| it.caret_bounds(hidden, false)).is_none());
    page.press("up");
    assert!(
        page.read(|it| it.caret_bounds(hidden, false)).is_some(),
        "opens for the caret"
    );

    page.window(|window, cx| {
        let to = window.find_by_label("Title").bounds().center();
        window.pointer_down(to, MouseButton::Left, cx);
        window.pointer_up(to, MouseButton::Left, cx);
    });
    page.press("secondary-a");
    page.window(|window, cx| window.input("Even more", cx));
    let document = page.read(|it| it.document()).unwrap();
    assert_eq!(document["content"][0]["attrs"]["title"], "Even more");
}

#[gpui_kit::test]
fn input_method(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([paragraph("a")]));
    page.put((0, 1), (0, 1));
    let editor = page.editor();
    let compose = |page: &mut Page, text: &str| {
        page.window(|window, cx| {
            let handler = ElementInputHandler::new(Bounds::default(), editor.clone());
            let mut input = TestInput::new(handler, window);
            let end = text.encode_utf16().count();
            input.compose_text(None, text, Some(end..end), cx);
            input.marked_text_range(cx)
        })
    };
    assert_eq!(compose(&mut page, "に"), Some(1..2));
    assert_eq!(compose(&mut page, "にほ"), Some(1..3));
    let underlined = page.read(|it| it.editor.composing().map(|(_, range)| range));
    assert_eq!(underlined, Some(1..7));
    page.window(|window, cx| {
        let handler = ElementInputHandler::new(Bounds::default(), editor.clone());
        TestInput::new(handler, window).commit_text("日本", cx);
    });
    assert_eq!(page.shown(), "a日本");
    assert!(page.read(|it| it.editor.composing().is_none()));

    // On Windows the input method goes on after a click, and gives its text only then.
    page.show(json!([paragraph("a b")]));
    page.put((0, 1), (0, 1));
    let editor = page.editor();
    let to = page.at(0, 0);
    page.window(|window, cx| {
        editor.update(cx, |it, _| it.waits = true);
        let handler = ElementInputHandler::new(Bounds::default(), editor.clone());
        TestInput::new(handler, window).compose_text(None, "に", None, cx);
        window.pointer_down(to, MouseButton::Left, cx);
        assert!(!editor.read(cx).after.is_empty());
        // Two clicks before the next frame.
        window.pointer_down(to, MouseButton::Left, cx);
        assert!(!editor.update(cx, |it, cx| it.accepts_text_input(window, cx)));
        let handler = ElementInputHandler::new(Bounds::default(), editor.clone());
        TestInput::new(handler, window).commit_text("日", cx);
    });
    assert_eq!(page.shown(), "a日 b", "once, and where it was typed");
    assert_eq!(page.caret(), (0, 0));

    // Nothing that is half done becomes a list, or opens a menu.
    page.show(json!([paragraph("")]));
    let editor = page.editor();
    let compose = |page: &mut Page, text: &str| {
        page.window(|window, cx| {
            let handler = ElementInputHandler::new(Bounds::default(), editor.clone());
            TestInput::new(handler, window).compose_text(None, text, Some(0..text.len()), cx);
        });
    };
    compose(&mut page, "- ");
    assert_eq!(page.shown().trim(), "-");
    compose(&mut page, "/");
    assert!(!page.has("suggestions"));
}

#[gpui_kit::test]
fn for_a_screen_reader(cx: &mut TestAppContext) {
    let mut page = Page::new(
        cx,
        json!([
        {"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": "Boats"}]},
        paragraph("They float")]),
    );
    page.put((1, 0), (1, 4));
    VisualTestContext::from_window(page.window, page.cx).simulate_accessibility_activation();
    page.window(|window, _| window.refresh());
    let tree = page.window(|window, _| window.debug_a11y_tree_json().expect("a tree"));
    println!("{tree:#}");
    let tree = tree.to_string();
    let level = ["\"level\":2", "\"level\": 2"];
    assert!(
        level.iter().any(|part| tree.contains(part)),
        "the level of the heading"
    );
    let places = page.read(|it| it.places.clone());
    let mut letter = |at| {
        let spot = Spot {
            text: page.read(|it| it.editor.selection().head.text),
            at,
        };
        places
            .borrow()
            .a11y_position(spot)
            .map(|it| it.character_index)
    };
    assert_eq!(
        (letter(0), letter(4)),
        (Some(0), Some(4)),
        "what is selected"
    );
    for part in [
        "MultilineTextInput",
        "Description",
        "Heading",
        "Boats",
        "They float",
    ] {
        assert!(tree.contains(part), "{part}");
    }
}

/// The rows of such text go back through its letters. Only a real text system does that.
#[cfg_attr(
    target_os = "macos",
    ignore = "a Mac draws text on the main thread only"
)]
#[test]
fn from_right_to_left() {
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let dispatcher = gpui_kit::TestDispatcher::new(0);
    let mut cx = TestAppContext::build_with_text_system(dispatcher, None, text_system);
    let words = format!("abc {}", "שלום עולם זה טקסט ארוך ".repeat(12));
    let mut page = Page::new(&mut cx, json!([paragraph(&words)]));
    let all = page.read(|it| length(&it.editor.nodes()[0]));
    let goes_back = |it: &RichText| {
        it.places
            .borrow()
            .leaves
            .values()
            .any(element::Leaf::has_row_back)
    };
    // On Windows, the letters of no row go back.
    assert!(
        page.read(goes_back) || cfg!(windows),
        "or this tests nothing"
    );
    for (at, _) in words.char_indices().step_by(29) {
        page.put((0, at), (0, at));
    }
    for y in [120., 140., 160.] {
        page.window(|window, cx| {
            window.pointer_down(point(px(400.), px(y)), MouseButton::Left, cx);
            window.pointer_up(point(px(400.), px(y)), MouseButton::Left, cx);
        });
    }
    page.put((0, 0), (0, all));
    page.press("home end down up shift-up shift-down pageup pagedown");
    page.press("secondary-a");
    page.write("x");
    assert_eq!(page.shown(), "x");
}

fn who(id: &str, name: &str, email: &str) -> Person {
    Person {
        id: id.into(),
        name: name.into(),
        email: (!email.is_empty()).then(|| email.into()),
    }
}

fn kim() -> Person {
    who("kim", "Kim de Vries", "")
}

/// Jira, as far as people go.
#[derive(Default)]
struct Jira {
    answer: Mutex<Option<Vec<Person>>>,
    asked: Mutex<Vec<String>>,
}

impl Jira {
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

fn jira(known: &[Person], jira: &Arc<Jira>) -> Mentionable {
    let jira = jira.clone();
    Mentionable {
        known: known.into(),
        find: Arc::new(move |text| {
            jira.asked.lock().unwrap().push(text.into());
            jira.answer.lock().unwrap().clone().ok_or(ApiError::Offline)
        }),
    }
}

#[gpui_kit::test]
fn mention(cx: &mut TestAppContext) {
    const REST: Duration = Duration::from_millis(251);
    let mut page = Page::everything(cx);
    let fake = Arc::new(Jira::default());
    let on_it = who("zoe", "Zoe Akkerman", "");
    page.people = Some(jira(&[on_it.clone(), kim()], &fake));
    let wait = |page: &mut Page, time: Duration| {
        page.cx.executor().advance_clock(time);
        page.window(|_, _| ());
    };
    let start = |page: &mut Page, text: &str| {
        page.show(json!([paragraph(text)]));
        page.put((0, text.len()), (0, text.len()));
    };

    start(&mut page, "");
    page.write("sam@example.com");
    wait(&mut page, REST);
    assert!(!page.has("suggestions"));
    assert_eq!(fake.asked(), [""; 0]);

    // Who Jirst knows comes at once, in the order it was given, and those of Jira below them.
    let other_kim = who("kim2", "Kim de Vries", "kim2@example.com");
    let with_mail = who("kim", "Kim de Vries", "kim@example.com");
    *fake.answer.lock().unwrap() = Some(vec![other_kim, who("kit", "Kit", ""), with_mail]);
    start(&mut page, "ask ");
    page.write("@");
    assert_eq!(page.offered(), ["Zoe Akkerman", "Kim de Vries"]);
    page.write("k");
    assert_eq!(page.offered(), ["Kim de Vries"]);
    assert!(page.has("suggestions-note"), "there can be more of them");
    wait(&mut page, Duration::from_millis(200));
    page.write("i");
    wait(&mut page, Duration::from_millis(200));
    assert_eq!(fake.asked(), [""; 0], "only after a rest");
    wait(&mut page, REST);
    assert_eq!(fake.asked(), ["ki"]);
    assert_eq!(page.offered(), ["Kim de Vries", "Kim de Vries", "Kit"]);
    page.window(|window, _| {
        window.find_by_label("Kim de Vries, kim@example.com");
        window.find_by_label("Kim de Vries, kim2@example.com");
    });
    // What Jira said before stays while it's asked again.
    page.write("m d");
    assert_eq!(page.offered(), ["Kim de Vries", "Kim de Vries"]);
    page.press("down enter");
    assert_eq!(page.shown(), "ask mention() ", "with a space after it");
    let attrs = |page: &mut Page| {
        let document = page.read(|it| it.document()).unwrap();
        document["content"][0]["content"][1]["attrs"].clone()
    };
    let attrs = attrs(&mut page);
    assert_eq!(
        (&attrs["id"], &attrs["text"]),
        (&json!("kim2"), &json!("@Kim de Vries"))
    );
    wait(&mut page, REST);
    assert_eq!(fake.asked(), [""; 0], "the question is over");
    assert!(!page.has("suggestions"));
    // One piece, and one step back.
    page.press("backspace backspace");
    assert_eq!(page.shown(), "ask ");
    page.press("secondary-z secondary-z secondary-z");
    assert_eq!(page.shown(), "ask @kim d");

    // No row moves under the mouse: what Jira says waits until it's gone.
    let first = ("suggestion", 0_usize);
    let row = |page: &mut Page| page.window(|window, _| window.find(first).bounds());
    let to_the_side = point(px(1.), px(1.));
    for leave in [true, false] {
        start(&mut page, "");
        page.write("@k");
        let before = row(&mut page);
        point_at(&mut page, before.center());
        // The mouse lies still while you type on.
        page.write("i");
        let before = row(&mut page);
        wait(&mut page, REST);
        fake.asked();
        assert_eq!(page.offered(), ["Kim de Vries"]);
        assert_eq!(row(&mut page), before);
        page.window(|window, _| {
            window.find_by_label("Move away to see more from Jira");
        });
        if leave {
            point_at(&mut page, to_the_side);
        } else {
            page.press("down");
        }
        assert_eq!(page.offered().len(), 3);
    }

    // Two of the same name, and only Jira has their addresses.
    let known = page.people.take();
    let twins = ["kim", "kim2"].map(|id| who(id, "Kim de Vries", ""));
    page.people = Some(jira(&twins, &fake));
    start(&mut page, "");
    page.write("@kim");
    let first_row = row(&mut page).center();
    point_at(&mut page, first_row);
    wait(&mut page, REST);
    page.window(|window, _| {
        window.find_by_label("Move away to see more from Jira");
    });
    point_at(&mut page, to_the_side);
    page.window(|window, _| {
        window.find_by_label("Kim de Vries, kim@example.com");
    });
    fake.asked();
    page.people = known;

    // The other lists have nothing to wait for, and keep the row that is on.
    start(&mut page, "");
    page.write("/");
    let third = page.window(|window, _| window.find(("suggestion", 2_usize)).bounds().center());
    point_at(&mut page, third);
    let chosen = |page: &mut Page| page.read(|it| it.suggest.as_ref().unwrap().chosen);
    assert_eq!(chosen(&mut page), 2);
    page.press("down");
    assert_eq!(chosen(&mut page), 3);
    point_at(&mut page, to_the_side);
    assert_eq!(chosen(&mut page), 3);

    // Escape closes only the list, and an answer doesn't open it again.
    start(&mut page, "");
    page.write("@ki");
    page.press("escape");
    assert_eq!(page.left(), 0);
    wait(&mut page, REST);
    assert!(!page.has("suggestions"));
    page.write("m");
    wait(&mut page, REST);
    assert!(!page.has("suggestions"));
    assert_eq!(fake.asked(), [""; 0]);
    assert_eq!(page.shown(), "@kim");

    // An answer that comes in somewhere else does nothing.
    start(&mut page, "a");
    page.write(" @ki");
    page.press("home");
    wait(&mut page, REST);
    assert!(!page.has("suggestions"));

    // Not a name: Jira is asked once, and Enter is just Enter.
    *fake.answer.lock().unwrap() = Some(Vec::new());
    start(&mut page, "");
    page.write("@home");
    assert!(page.has("suggestions-note"));
    page.press("down");
    wait(&mut page, REST);
    assert!(!page.has("suggestions-note"));
    fake.asked();
    start(&mut page, "");
    page.write("@home");
    wait(&mut page, REST);
    page.window(|window, _| {
        window.find_by_label("Nobody found");
    });
    page.write(" is where");
    wait(&mut page, REST);
    assert!(!page.has("suggestions-note"));
    assert_eq!(fake.asked(), ["home"]);
    page.press("enter");
    assert_eq!(page.shown(), "@home is where | ");

    *fake.answer.lock().unwrap() = None;
    start(&mut page, "");
    page.write("@zo");
    wait(&mut page, REST);
    assert_eq!(page.offered(), ["Zoe Akkerman"]);
    page.window(|window, _| {
        window.find_by_label("No connection: only people Jirst knows");
    });
    page.press("enter");
    assert_eq!(page.shown(), "mention() ");

    start(&mut page, "for");
    page.press_button("mention");
    assert_eq!(page.offered().len(), 2);
    page.press("escape");
    page.show(json!([paragraph("ask Kim")]));
    page.put((0, 4), (0, 7));
    page.press_button("mention");
    assert_eq!(page.shown(), "ask Kim @");
    start(&mut page, "for");
    page.press_button("mention");
    let zoe = ("suggestion", 0_usize);
    page.press_button(zoe);
    assert_eq!(page.shown(), "for mention() ");
}

#[gpui_kit::test]
fn files_and_pictures(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([paragraph("one"), paragraph("two")]));
    let image = Image::from_bytes(gpui_kit::ImageFormat::Png, vec![1]);
    let paths = |name: &str| ExternalPaths([PathBuf::from(name)].into_iter().collect());
    let paste = |page: &mut Page, entries: Vec<ClipboardEntry>| {
        page.cx.write_to_clipboard(ClipboardItem { entries });
        page.press("secondary-v");
        page.said.take()
    };
    let text = |text: &str| ClipboardEntry::String(ClipboardString::new(text.into()));
    let picture = ClipboardEntry::Image(image.clone());
    assert_eq!(
        paste(&mut page, vec![picture.clone()]),
        [RichTextEvent::Picture(image)]
    );
    let files = vec![
        text("a.pdf"),
        picture.clone(),
        ClipboardEntry::ExternalPaths(paths("/a.pdf")),
    ];
    let one_file = |name: &str| [RichTextEvent::Files(vec![name.into()])];
    assert_eq!(paste(&mut page, files), one_file("/a.pdf"));
    assert_eq!(page.shown(), "one | two");
    // Word gives a picture of the text too.
    assert_eq!(paste(&mut page, vec![picture, text("and")]), []);
    assert_eq!(page.shown(), "andone | two");

    let to = page.at(1, 1);
    drop_file(&mut page, to);
    assert_eq!(page.said.take(), one_file("/b.png"));
    assert_eq!(page.caret(), (1, 1), "where it was dropped");
}

fn point_at(page: &mut Page, position: Point<Pixels>) {
    let moved = MouseMoveEvent {
        position,
        ..MouseMoveEvent::default()
    };
    page.window(|window, cx| _ = window.dispatch_event(PlatformInput::MouseMove(moved), cx));
    page.window(|_, _| ());
}

/// Drops `/b.png` as the system does: no mouse event says where.
fn drop_file(page: &mut Page, position: Point<Pixels>) {
    let paths = ExternalPaths([PathBuf::from("/b.png")].into_iter().collect());
    for event in [
        FileDropEvent::Entered { position, paths },
        FileDropEvent::Pending { position },
        FileDropEvent::Submit { position },
    ] {
        page.window(|window, cx| _ = window.dispatch_event(PlatformInput::FileDrop(event), cx));
    }
}

/// The editor and the panel with the same document, and room for all of it.
struct Both {
    editor: Entity<RichText>,
    blocks: Rc<[adf::Block]>,
    around: Rc<Around>,
}

const WIDTH: f32 = 500.;

impl Render for Both {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let shown = rich_text::RichText::new("shown", self.blocks.clone(), self.around.clone());
        // The editor has 16 pixels and a line on both sides.
        gpui_kit::component::h_flex()
            .items_start()
            .size_full()
            .child(div().w(px(WIDTH + 34.)).h_full().child(self.editor.clone()))
            .child(div().w(px(WIDTH)).child(shown))
    }
}

/// The height of this in the editor, and in the panel. Expands are open or closed in both.
fn heights(cx: &mut TestAppContext, content: &Value, is_open: bool) -> (Pixels, Pixels) {
    let document = json!({"type": "doc", "version": 1, "content": content});
    let around = Rc::new(Around::default());
    let mut editor = None;
    let window = cx.open_window(size(px(1100.), px(9000.)), |window, cx| {
        let about = About {
            pictures: around.clone(),
            ..About::default()
        };
        let view = cx.new(|cx| RichText::new(Some(&document), about, window, cx));
        editor = Some(view.clone());
        let blocks = adf::read(&document).into();
        let both = cx.new(|_| Both {
            editor: view,
            blocks,
            around,
        });
        Root::new(both, window, cx)
    });
    let editor = editor.unwrap();
    let titles = |nodes: &[Node]| {
        let expands = nodes.iter().filter(|it| match it {
            Node::Holder(it) => matches!(it.kind, Holder::Expand { .. }),
            _ => false,
        });
        expands.map(Node::key).collect::<Vec<_>>()
    };
    let frame = |window: AnyWindowHandle, cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    let window: AnyWindowHandle = window.into();
    let expands = editor.update(cx, |it, _| {
        let expands = titles(it.editor.nodes());
        if !is_open {
            it.folded.extend(&expands);
        }
        expands.len()
    });
    frame(window, cx);
    for index in 1..=if is_open { expands } else { 0 } {
        cx.update_window(window, |_, window, cx| {
            window.click(("expand", index), cx);
        })
        .unwrap();
        frame(window, cx);
    }
    let of_panel = cx
        .update_window(window, |_, window, _| {
            window.find("shown").bounds().size.height
        })
        .unwrap();
    let of_editor = editor.update(cx, |it, _| {
        let at = |index| it.list.bounds_for_item(index).expect("drawn");
        at(it.listed.len() - 1).bottom() - at(0).top()
    });
    (of_editor, of_panel)
}

#[gpui_kit::test]
fn looks_like_the_panel(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        init(cx);
    });
    let documents = [
        include_str!("../../../core/src/adf/everything.json"),
        include_str!("../panel/rich_text/usual.json"),
    ];
    let mut wrong = Vec::new();
    for document in documents {
        let document: Value = serde_json::from_str(document).unwrap();
        // One by one, so it says which one differs, and then with the room between them.
        let all = document["content"].as_array().unwrap();
        let each = all.iter().map(|block| json!([block]));
        for content in each.chain([json!(all)]) {
            for is_open in [true, false] {
                let (editor, panel) = heights(cx, &content, is_open);
                if (editor - panel).abs() > px(0.5) {
                    let kind = match content.as_array().unwrap().as_slice() {
                        [one] => one["type"].to_string(),
                        _ => "everything".into(),
                    };
                    wrong.push(format!("{kind}: {editor} and not {panel}, open: {is_open}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[gpui_kit::test]
fn template_from_the_menu(cx: &mut TestAppContext) {
    let mut page = Page::new(cx, json!([paragraph("")]));
    page.write("/meet");
    assert_eq!(page.offered(), ["Meeting notes", "Templates"]);
    page.press("enter");
    let shown = page.shown();
    assert!(shown.contains("h2(Goals)"), "{shown}");
    page.press("secondary-z");
    assert_eq!(page.shown(), "/meet");

    page.show(json!([paragraph("")]));
    page.write("/templates");
    page.press("enter");
    assert!(page.has("templates"));
    page.window(|window, _| assert!(!window.find_all_by_label("Status update").is_empty()));
    // The second one.
    page.press("down enter");
    assert!(!page.has("templates"));
    let shown = page.shown();
    assert!(shown.contains("h2(Risks and questions)"), "{shown}");
}

/// Without a page in the browser, as in a form or on a new work item, nothing offers to open it.
#[gpui_kit::test]
fn synced_block_without_a_page(cx: &mut TestAppContext) {
    let copy = json!({"type": "syncBlock", "attrs": {"resourceId": "s"}});
    let mut page = Page::new(cx, json!([paragraph(""), copy]));
    page.write("/sync");
    assert_eq!(page.offered(), Vec::<String>::new());
    let copy = page.key(1);
    page.press_button(("whole", copy));
    assert!(!page.has("popup"));
    page.window(|window, _| {
        assert!(
            window
                .find_all_by_label("Open in browser: synced block")
                .is_empty()
        );
    });
}
